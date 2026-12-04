//! Wiki 文件附件:编辑器插入非图片文件的单次直传 / 公开下载 / 删除。
//! 与图床同走 storage 通用层(category="wiki_file"),上传即 inc_ref 置 1,防止 24h GC 清理正文引用;
//! 下载一律 Content-Disposition: attachment + nosniff,避免 HTML/JS 附件被浏览器内联执行。

use axum::{
    Json,
    body::Body,
    extract::{Multipart, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::http::{
    error::{ApiEnvelope, AppError, success},
    extractors::CurrentUser,
};
use crate::modules::attachments::handlers::percent_encoding;
use crate::modules::storage::service::{self, StorageError};
use crate::modules::storage::upload_staging::{RangeParse, parse_range_header};
use crate::state::AppState;

/// 单个附件上限 50MB
pub const WIKI_FILE_MAX_BYTES: usize = 50 * 1024 * 1024;

const CATEGORY: &str = "wiki_file";

#[derive(Debug, Serialize)]
pub struct WikiFileView {
    pub file_id: Uuid,
    /// 可直接嵌入 markdown 链接的 URL
    pub url: String,
    pub name: String,
    pub mime_type: String,
    pub byte_size: i64,
}

fn map_err(e: StorageError) -> AppError {
    match e {
        StorageError::NotFound(_) => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "附件不存在".to_owned(),
        },
        StorageError::InvalidInput(msg) => AppError::bad_request(msg),
        StorageError::Database(error) => {
            tracing::error!(?error, "wiki file db failed");
            AppError::internal("附件服务暂时不可用")
        }
        StorageError::Io(error) => {
            tracing::error!(%error, "wiki file io failed");
            AppError::internal("附件存储暂时不可用")
        }
    }
}

fn file_url(file_id: Uuid) -> String {
    format!("/api/v1/wiki/files/{file_id}/content")
}

/// POST /wiki/files:multipart 字段 "file" 单次直传,文件类型不限。
pub async fn upload_file(State(state): State<AppState>, current_user: CurrentUser, mut multipart: Multipart) -> Result<Json<ApiEnvelope<WikiFileView>>, AppError> {
    let (staged_path, name, content_type) = super::receive_to_staging(&state.config.upload_dir, &mut multipart, "file", WIKI_FILE_MAX_BYTES, "附件", "附件").await?;

    let file = match service::upload_single(
        &state.db,
        &staged_path,
        &state.config.upload_dir,
        CATEGORY,
        Some(current_user.user_id),
        name.as_deref(),
        content_type.as_deref(),
        WIKI_FILE_MAX_BYTES,
    )
    .await
    {
        Ok(file) => file,
        Err(e) => {
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(map_err(e));
        }
    };
    // 引用计数置 1:视为被文档引用,避免 24h GC 误清正文附件
    service::inc_ref(&state.db, file.id).await.map_err(map_err)?;
    let view = WikiFileView {
        file_id: file.id,
        url: file_url(file.id),
        name: file.original_name,
        mime_type: file.mime_type,
        byte_size: file.byte_size,
    };
    Ok(success(view))
}

/// GET /wiki/files/{file_id}/content:公开下载(file_id 不可猜即访问凭证,markdown 链接直点)。
/// 一律 attachment + nosniff,强制浏览器落盘而不是内联渲染。
///
/// 但**支持单区间 Range(206/416)**,与 `attachments::handlers::content` 同一套解析:
/// 媒体元素(`<audio>` / `<video>`)靠它才能拖进度条 —— 实测没有 Range 时浏览器把该资源
/// 判为**不可 seek**(`buffered=[0,120]` 却 `seekable=[0,0]`,整段下完也拖不动)。
pub async fn file_content(State(state): State<AppState>, Path(file_id): Path<Uuid>, headers: HeaderMap) -> Result<Response, AppError> {
    let meta = service::find_file_by_id(&state.db, file_id).await.map_err(map_err)?;
    if meta.category != CATEGORY {
        return Err(AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "附件不存在".to_owned(),
        });
    }
    let content = service::open_storage_content(&state.db, file_id, &state.config.upload_dir).await.map_err(map_err)?;
    let encoded = percent_encoding(meta.original_name.as_bytes());
    let size = content.byte_size;
    // If-Range 命中(或未带)才应用 Range;不匹配说明资源可能已变,回退 200 全量。
    let if_range_matches = headers.get(header::IF_RANGE).and_then(|value| value.to_str().ok()).is_none_or(|value| value.trim() == content.etag);
    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .filter(|_| if_range_matches)
        .map(|value| parse_range_header(value, size));
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, content.mime_type)
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"file\"; filename*=UTF-8''{encoded}"))
        .header(header::CACHE_CONTROL, "private, max-age=31536000, immutable")
        .header("X-Content-Type-Options", "nosniff")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, content.etag);
    match range {
        Some(RangeParse::Unsatisfiable) => builder
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{size}"))
            .body(Body::empty())
            .map_err(|_| AppError::internal("附件读取暂时不可用")),
        Some(RangeParse::Satisfiable(start, end)) => {
            let mut file = content.file;
            file.seek(SeekFrom::Start(start)).await.map_err(|error| AppError::internal(format!("附件读取暂时不可用：{error}")))?;
            let length = end - start + 1;
            let stream = ReaderStream::with_capacity(file.take(length), 64 * 1024);
            builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"))
                .header(header::CONTENT_LENGTH, length.to_string())
                .body(Body::from_stream(stream))
                .map_err(|_| AppError::internal("附件读取暂时不可用"))
        }
        _ => {
            let stream = ReaderStream::with_capacity(content.file, 256 * 1024);
            builder
                .status(StatusCode::OK)
                .header(header::CONTENT_LENGTH, size.to_string())
                .body(Body::from_stream(stream))
                .map_err(|_| AppError::internal("附件读取暂时不可用"))
        }
    }
}

/// DELETE /wiki/files/{file_id}:引用计数 -1,仅上传者本人可操作。归零后由 GC 物理清理。
pub async fn delete_file(State(state): State<AppState>, current_user: CurrentUser, Path(file_id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    let meta = service::find_file_by_id(&state.db, file_id).await.map_err(map_err)?;
    if meta.category != CATEGORY {
        return Err(AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "附件不存在".to_owned(),
        });
    }
    if meta.uploaded_by != Some(current_user.user_id) {
        return Err(AppError {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: "仅上传者本人可删除附件".to_owned(),
        });
    }
    service::dec_ref(&state.db, file_id).await.map_err(map_err)?;
    Ok(success(serde_json::json!({ "message": "附件已删除" })))
}
