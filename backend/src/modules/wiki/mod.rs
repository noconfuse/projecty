pub mod annotations;
pub mod ast;
pub mod blame;
pub mod collab;
pub mod crdt;
pub mod files;
pub mod folders;
pub mod handlers;
pub mod images;
pub mod manual;
pub mod md_to_pm;
pub mod routes;
pub mod sections;
pub mod service;
pub mod version_handlers;
pub mod versions;

use std::path::{Path, PathBuf};

use axum::{extract::Multipart, http::StatusCode};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::http::error::AppError;

/// axum 的 `MultipartError` 把 `Display` 写死成 `Error parsing multipart/form-data request`，
/// 真正原因只在 `source()` 里。前端 toast 直接显示后端 message，所以这里技术细节进日志，
/// 对用户只说中文结论；body-limit 超限尤其要说清大小，不能报成"解析失败"。
fn multipart_error_message(status: StatusCode, noun: &str, max_bytes: usize) -> String {
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        format!("{noun}大小不能超过 {} MB", max_bytes / 1024 / 1024)
    } else {
        format!("{noun}读取失败，请重试")
    }
}

fn map_multipart_error(e: axum::extract::multipart::MultipartError, noun: &str, max_bytes: usize) -> AppError {
    let source = std::error::Error::source(&e).map(|s| s.to_string()).unwrap_or_default();
    tracing::warn!(%source, "{noun} multipart 解析失败");
    AppError::bad_request(multipart_error_message(e.status(), noun, max_bytes))
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, extract::FromRequest, http::{Request, StatusCode, header::CONTENT_TYPE}};

    use super::{multipart_error_message, receive_to_staging};

    #[test]
    fn multipart_error_is_user_facing_chinese() {
        let max = 50 * 1024 * 1024;
        assert_eq!(multipart_error_message(StatusCode::PAYLOAD_TOO_LARGE, "附件", max), "附件大小不能超过 50 MB");
        assert_eq!(multipart_error_message(StatusCode::BAD_REQUEST, "附件", max), "附件读取失败，请重试");
        assert!(!multipart_error_message(StatusCode::INTERNAL_SERVER_ERROR, "图片", max).contains("multipart"));
    }

    /// 压缩包没有格式白名单：扩展名按最后一段 gz 存，MIME 用浏览器声明值。
    #[tokio::test]
    async fn tar_gz_attachment_is_accepted() {
        let boundary = "pujie-tar-gz-test";
        let mut body = Vec::new();
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"demo.tar.gz\"\r\nContent-Type: application/gzip\r\n\r\n").as_bytes());
        body.extend_from_slice(b"fake tar.gz payload");
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let request = Request::builder()
            .header(CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(Body::from(body))
            .unwrap();
        let mut multipart = axum::extract::Multipart::from_request(request, &()).await.unwrap();

        let upload_dir = std::env::temp_dir().join(format!("pujie-wiki-upload-{}", uuid::Uuid::new_v4()));
        let (staged, name, mime) = receive_to_staging(&upload_dir, &mut multipart, "test", 1024, "附件", "附件")
            .await
            .unwrap();
        assert_eq!(name.as_deref(), Some("demo.tar.gz"));
        assert_eq!(mime.as_deref(), Some("application/gzip"));
        assert_eq!(tokio::fs::read(&staged).await.unwrap(), b"fake tar.gz payload");
        let _ = tokio::fs::remove_dir_all(&upload_dir).await;
    }
}

/// multipart "file" 字段接收到 .staging 临时文件:files/images 两个上传入口共用。
/// 返回 (暂存路径, 原始文件名, 声明的 content_type);超限或失败时由调用方继续持有/清理临时文件。
/// `temp_prefix` 区分临时文件名前缀;`noun`/`service_label` 保留各入口原有错误文案(附件/图片、附件/图床)。
pub(crate) async fn receive_to_staging(
    upload_dir: &Path,
    multipart: &mut Multipart,
    temp_prefix: &str,
    max_bytes: usize,
    noun: &str,
    service_label: &str,
) -> Result<(PathBuf, Option<String>, Option<String>), AppError> {
    let staged_path = upload_dir.join(".staging").join(format!("{temp_prefix}-{}.part", Uuid::new_v4().simple()));
    if let Some(parent) = staged_path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| AppError::internal(format!("{service_label}存储暂时不可用：{e}")))?;
    }
    let mut received: Option<(Option<String>, Option<String>)> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| map_multipart_error(e, noun, max_bytes))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let name = field.file_name().map(|v| v.to_owned());
        let content_type = field.content_type().map(|v| v.to_owned());
        let mut writer = tokio::fs::File::create(&staged_path)
            .await
            .map_err(|e| AppError::internal(format!("{service_label}存储暂时不可用：{e}")))?;
        let mut byte_size: u64 = 0;
        let mut oversize = false;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| map_multipart_error(e, noun, max_bytes))?
        {
            byte_size += chunk.len() as u64;
            if byte_size > max_bytes as u64 {
                oversize = true;
                break;
            }
            writer.write_all(&chunk).await.map_err(|e| AppError::internal(format!("{service_label}存储暂时不可用：{e}")))?;
        }
        writer.flush().await.map_err(|e| AppError::internal(format!("{service_label}存储暂时不可用：{e}")))?;
        drop(writer);
        if oversize {
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(AppError::bad_request(format!("{noun}大小不能超过 {} MB", max_bytes / 1024 / 1024)));
        }
        received = Some((name, content_type));
        break;
    }
    let (name, content_type) = received.ok_or_else(|| AppError::bad_request("需要上传名为 file 的文件"))?;
    Ok((staged_path, name, content_type))
}
