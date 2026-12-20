//! Wiki 图床:编辑器插图的单次直传 / 公开读取 / 删除。
//! 走 storage 通用层(category="image"),上传即 inc_ref 置 1,防止 24h GC 清理正文引用图;
//! 孤儿图(上传后未插入正文)由调用方显式 DELETE 清理。

use axum::{
    Json,
    body::Body,
    extract::{Multipart, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use serde::Serialize;
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::http::{
    error::{ApiEnvelope, AppError, success},
    extractors::CurrentUser,
};
use crate::modules::storage::service::{self, StorageError};
use crate::state::AppState;

/// 单张图片上限 10MB
pub const WIKI_IMAGE_MAX_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct WikiImageView {
    pub file_id: Uuid,
    /// 可直接嵌入 markdown 的 URL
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
            message: "图片不存在".to_owned(),
        },
        StorageError::InvalidInput(msg) => AppError::bad_request(msg),
        StorageError::Database(error) => {
            tracing::error!(?error, "wiki image db failed");
            AppError::internal("图床服务暂时不可用")
        }
        StorageError::Io(error) => {
            tracing::error!(%error, "wiki image io failed");
            AppError::internal("图床存储暂时不可用")
        }
    }
}

fn image_url(file_id: Uuid) -> String {
    format!("/api/v1/wiki/images/{file_id}/content")
}

/// POST /wiki/images:multipart 字段 "file" 单次直传。
pub async fn upload_image(State(state): State<AppState>, current_user: CurrentUser, mut multipart: Multipart) -> Result<Json<ApiEnvelope<WikiImageView>>, AppError> {
    let (staged_path, name, content_type) = super::receive_to_staging(&state.config.upload_dir, &mut multipart, "img", WIKI_IMAGE_MAX_BYTES, "图片", "图床").await?;

    // 仅接受图片:按 magic bytes 嗅探,拒绝改扩展名伪装
    let mut head = vec![0u8; 32];
    let head_len = {
        let mut f = tokio::fs::File::open(&staged_path).await.map_err(|e| AppError::internal(format!("图床存储暂时不可用：{e}")))?;
        tokio::io::AsyncReadExt::read(&mut f, &mut head)
            .await
            .map_err(|e| AppError::internal(format!("图床存储暂时不可用：{e}")))?
    };
    head.truncate(head_len);
    match service::sniff_image_mime(&head) {
        Some(mime) if mime.starts_with("image/") => {}
        _ => {
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(AppError::bad_request("仅支持 PNG / JPEG / GIF / WebP 图片"));
        }
    }

    let file = match service::upload_single(
        &state.db,
        &staged_path,
        &state.config.upload_dir,
        "image",
        Some(current_user.user_id),
        name.as_deref(),
        content_type.as_deref(),
        WIKI_IMAGE_MAX_BYTES,
    )
    .await
    {
        Ok(file) => file,
        Err(e) => {
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(map_err(e));
        }
    };
    // 引用计数置 1:视为被文档引用,避免 24h GC 误清正文图片
    service::inc_ref(&state.db, file.id).await.map_err(map_err)?;
    let view = WikiImageView {
        file_id: file.id,
        url: image_url(file.id),
        name: file.original_name,
        mime_type: file.mime_type,
        byte_size: file.byte_size,
    };
    Ok(success(view))
}

/// GET /wiki/images/{file_id}/content:公开读取(file_id 不可猜即访问凭证,供 <img> 嵌入)。
/// 仅限 category="image" 的文件,防止借用 file_id 绕过任务权限读取附件。
pub async fn image_content(State(state): State<AppState>, Path(file_id): Path<Uuid>, _headers: HeaderMap) -> Result<Response, AppError> {
    let meta = service::find_file_by_id(&state.db, file_id).await.map_err(map_err)?;
    if meta.category != "image" {
        return Err(AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "图片不存在".to_owned(),
        });
    }
    let content = service::open_storage_content(&state.db, file_id, &state.config.upload_dir).await.map_err(map_err)?;
    let stream = ReaderStream::with_capacity(content.file, 256 * 1024);
    Response::builder()
        .header(header::CONTENT_TYPE, content.mime_type)
        .header(header::CONTENT_DISPOSITION, "inline")
        .header(header::CACHE_CONTROL, "private, max-age=31536000, immutable")
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CONTENT_LENGTH, content.byte_size.to_string())
        .header(header::ETAG, content.etag)
        .body(Body::from_stream(stream))
        .map_err(|_| AppError::internal("图片读取暂时不可用"))
}

/// DELETE /wiki/images/{file_id}:引用计数 -1,仅上传者本人可操作。归零后由 GC 物理清理。
pub async fn delete_image(State(state): State<AppState>, current_user: CurrentUser, Path(file_id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    let meta = service::find_file_by_id(&state.db, file_id).await.map_err(map_err)?;
    if meta.category != "image" {
        return Err(AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "图片不存在".to_owned(),
        });
    }
    if meta.uploaded_by != Some(current_user.user_id) {
        return Err(AppError {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: "仅上传者本人可删除图片".to_owned(),
        });
    }
    service::dec_ref(&state.db, file_id).await.map_err(map_err)?;
    Ok(success(serde_json::json!({ "message": "图片已删除" })))
}
