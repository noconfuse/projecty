//! 分片上传暂存与上传工具的共享实现。
//! attachments 与 storage 两个模块的分片上传机制原本各有一份逐字雷同的拷贝,
//! 此处统一收口纯机械部分(校验/暂存落盘/分片拼接/Range 解析);
//! 业务差异(落库表、权限校验、审计日志、错误类型)仍留在各自模块的 service.rs。
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

/// 会话最长保留时长:超时无活动的会话在下次 init 时连同分片一起清理。
pub const SESSION_STALE_AFTER_HOURS: i64 = 24;

/// 声明 content_type 规范化:截掉 ; 参数,空白/过长/伪装图片类型兜底 octet-stream。
///
/// 统一决策(合并 attachments/storage 两份时取 attachments 版):不信任客户端声明的 image/*。
/// 普通文件的 MIME 来自客户端,不能据此把未嗅探出的内容标成 image/*;
/// 否则 SVG 或伪装成 image/png 的脚本文件会被 content 接口 inline 返回。
/// 图片真实类型由 sniff_image_mime 按 magic bytes 判定;走到这里说明嗅探未命中,
/// 声明的 image/* 一律降级为 application/octet-stream 存储,更安全。
pub fn normalize_declared_mime(content_type: Option<&str>) -> String {
    let mime = content_type
        .map(|value| value.split(';').next().unwrap_or("").trim())
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream");
    if mime.len() > 64 || mime.to_ascii_lowercase().starts_with("image/") {
        "application/octet-stream".to_owned()
    } else {
        mime.to_owned()
    }
}

/// 展示用文件名:只保留最终路径段,截断到 200 字符;空白时回退 fallback(各业务自定,如 image/file)。
pub fn sanitize_file_name(name: &str, fallback: &str) -> String {
    let base = Path::new(name).file_name().map(|value| value.to_string_lossy().to_string()).unwrap_or_else(|| fallback.to_owned());
    let trimmed = base.trim();
    if trimmed.is_empty() { fallback.to_owned() } else { trimmed.chars().take(200).collect() }
}

/// object_key 仅允许 UUIDv4 + 白名单扩展名的字符集,拒绝任何路径拼接输入。
pub fn valid_object_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 64 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

/// 客户端文件指纹(断点续传匹配键):非空、≤128、可打印 ASCII 且不含空格。
pub fn valid_client_file_key(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

pub fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// init 入参通用校验:失败返回错误文案,由调用方包成各自模块的 InvalidInput。
pub fn validate_init_input(total_bytes: i64, max_bytes: usize, client_file_key: &str, file_name: &str, client_sha256: Option<&str>) -> Result<(), String> {
    if total_bytes < 1 {
        return Err("上传文件不能为空".to_owned());
    }
    if total_bytes > max_bytes as i64 {
        return Err(format!("文件大小不能超过 {} MB", max_bytes / 1024 / 1024));
    }
    if !valid_client_file_key(client_file_key) {
        return Err("文件指纹格式无效".to_owned());
    }
    if file_name.trim().is_empty() {
        return Err("文件名不能为空".to_owned());
    }
    if let Some(sha256) = client_sha256
        && !valid_sha256(sha256)
    {
        return Err("文件校验值格式无效".to_owned());
    }
    Ok(())
}

// ---- 分片暂存(纯磁盘操作,与落库表无关) ----

pub fn staging_root(root: &Path) -> PathBuf {
    root.join(".staging")
}

pub fn staging_dir(root: &Path, upload_id: Uuid) -> PathBuf {
    staging_root(root).join(upload_id.to_string())
}

pub fn part_path(dir: &Path, index: i32) -> PathBuf {
    dir.join(format!("{index:06}.part"))
}

/// 两边恒为正数,向上取整手写避免依赖 div_ceil 的版本门槛。
pub fn total_chunks_of(total_bytes: i64, chunk_size: i64) -> i64 {
    (total_bytes + chunk_size - 1) / chunk_size
}

pub fn chunk_expected_size(total_bytes: i64, chunk_size: i64, index: i64) -> i64 {
    chunk_size.min(total_bytes - index * chunk_size)
}

/// 暂存目录清理:目录不存在视为已清理,其余仅记录不影响主流程。
pub async fn cleanup_staging(root: &Path, upload_id: Uuid) {
    if let Err(error) = tokio::fs::remove_dir_all(staging_dir(root, upload_id)).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "remove upload staging failed");
    }
}

/// 单个分片落盘:先写临时文件再 rename,并发重传同一分片也不会留下半截内容。
pub async fn write_part(dir: &Path, index: i32, bytes: &[u8]) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    let temp = dir.join(format!("{index:06}.part.{}.tmp", Uuid::new_v4().simple()));
    let mut writer = tokio::fs::File::create(&temp).await?;
    writer.write_all(bytes).await?;
    writer.flush().await?;
    drop(writer);
    tokio::fs::rename(&temp, part_path(dir, index)).await
}

/// 以磁盘为准核对全部分片(而非仅看回执):返回缺失或不完整的分片序号,
/// 崩溃产生的"有行无文件"也能被发现。
pub async fn find_missing_parts(dir: &Path, total_bytes: i64, chunk_size: i64) -> Vec<i64> {
    let mut missing = Vec::new();
    for index in 0..total_chunks_of(total_bytes, chunk_size) {
        let size = match tokio::fs::metadata(part_path(dir, index as i32)).await {
            Ok(meta) => meta.len() as i64,
            Err(_) => -1,
        };
        if size != chunk_expected_size(total_bytes, chunk_size, index) {
            missing.push(index);
        }
    }
    missing
}

/// 拼接全部分片为单个临时文件并计算整文件 sha256(供 client_sha256 比对)。
/// 拼接文件名带 UUID:并发 complete 同会话时避免 File::create 互相截断。
pub async fn assemble_parts(dir: &Path, total_chunks: i64) -> std::io::Result<(PathBuf, String)> {
    let assembled = dir.join(format!("assembled-{}.part", Uuid::new_v4()));
    let mut hasher = Sha256::new();
    let mut writer = tokio::fs::File::create(&assembled).await?;
    let mut buffer = vec![0u8; 256 * 1024];
    for index in 0..total_chunks {
        let mut reader = tokio::fs::File::open(part_path(dir, index as i32)).await?;
        loop {
            let read = reader.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            writer.write_all(&buffer[..read]).await?;
        }
    }
    writer.flush().await?;
    drop(writer);
    Ok((assembled, crate::common::hex_encode(&hasher.finalize())))
}

// ---- Range 分段下载 ----

#[derive(Debug, PartialEq, Eq)]
pub enum RangeParse {
    Satisfiable(u64, u64),
    Unsatisfiable,
    Ignore,
}

/// 单区间 Range 解析:多区间/畸形输入返回 Ignore 走 200 全量;
/// 起点越界或空后缀(bytes=-0)返回 Unsatisfiable 走 416。end 一律夹到 size-1。
pub fn parse_range_header(value: &str, size: u64) -> RangeParse {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return RangeParse::Ignore;
    };
    if spec.contains(',') {
        return RangeParse::Ignore;
    }
    let Some((start, end)) = spec.split_once('-') else {
        return RangeParse::Ignore;
    };
    let (start, end) = (start.trim(), end.trim());
    if start.is_empty() {
        // 后缀区间 bytes=-n:取最后 n 字节;n 超过文件大小视为整文件。
        let Ok(suffix) = end.parse::<u64>() else {
            return RangeParse::Ignore;
        };
        if size == 0 || suffix == 0 {
            return RangeParse::Unsatisfiable;
        }
        let suffix = suffix.min(size);
        return RangeParse::Satisfiable(size - suffix, size - 1);
    }
    let Ok(start) = start.parse::<u64>() else {
        return RangeParse::Ignore;
    };
    if start >= size {
        return RangeParse::Unsatisfiable;
    }
    let end = if end.is_empty() {
        size - 1
    } else {
        match end.parse::<u64>() {
            Ok(end) if end < start => return RangeParse::Ignore,
            Ok(end) => end.min(size - 1),
            Err(_) => return RangeParse::Ignore,
        }
    };
    RangeParse::Satisfiable(start, end)
}

#[cfg(test)]
mod tests {
    use super::{RangeParse, parse_range_header};

    /// 固定用 1000 字节的文件当夹具,省得每个用例都写 size。
    fn parse(value: &str) -> RangeParse {
        parse_range_header(value, 1000)
    }

    #[test]
    fn plain_range_returns_both_ends() {
        assert_eq!(parse("bytes=0-499"), RangeParse::Satisfiable(0, 499));
        // 单字节区间是合法的,别被当成空区间。
        assert_eq!(parse("bytes=0-0"), RangeParse::Satisfiable(0, 0));
    }

    #[test]
    fn open_ended_range_reaches_last_byte() {
        assert_eq!(parse("bytes=500-"), RangeParse::Satisfiable(500, 999));
        assert_eq!(parse("bytes=999-"), RangeParse::Satisfiable(999, 999));
    }

    #[test]
    fn suffix_range_counts_backwards_from_the_end() {
        assert_eq!(parse("bytes=-200"), RangeParse::Satisfiable(800, 999));
        // 后缀比文件还大 ⇒ 整文件,而不是 416。
        assert_eq!(parse("bytes=-2000"), RangeParse::Satisfiable(0, 999));
        assert_eq!(parse("bytes=-1000"), RangeParse::Satisfiable(0, 999));
    }

    #[test]
    fn end_is_clamped_to_last_byte() {
        // end 超界是**正常**的(浏览器常发 `bytes=0-` 后跟一个很大的 end),夹住即可。
        assert_eq!(parse("bytes=900-5000"), RangeParse::Satisfiable(900, 999));
    }

    #[test]
    fn start_past_eof_is_unsatisfiable() {
        // 起点越界走 416 —— wiki 媒体拖进度条时就是靠这个不被判成「资源已变」。
        assert_eq!(parse("bytes=1000-"), RangeParse::Unsatisfiable);
        assert_eq!(parse("bytes=1000-2000"), RangeParse::Unsatisfiable);
    }

    #[test]
    fn empty_suffix_is_unsatisfiable() {
        assert_eq!(parse("bytes=-0"), RangeParse::Unsatisfiable);
    }

    #[test]
    fn zero_byte_file_satisfies_nothing() {
        assert_eq!(parse_range_header("bytes=-5", 0), RangeParse::Unsatisfiable);
        assert_eq!(parse_range_header("bytes=0-", 0), RangeParse::Unsatisfiable);
    }

    #[test]
    fn reversed_and_malformed_ranges_are_ignored() {
        // 倒挂、非数字、缺横杠、多区间、单位不对、空串 —— 一律 Ignore ⇒ 调用方回 200 全量。
        // 注意 Ignore 与 Unsatisfiable 是**不同**的两态:前者 200、后者 416,别混。
        for value in ["bytes=5-3", "bytes=abc-", "bytes=0-abc", "bytes=100", "bytes=0-1,5-6", "items=0-5", "bytes=", ""] {
            assert_eq!(parse(value), RangeParse::Ignore, "应被忽略：{value:?}");
        }
    }

    #[test]
    fn tolerates_surrounding_whitespace() {
        assert_eq!(parse("  bytes= 0 - 499  "), RangeParse::Satisfiable(0, 499));
    }
}
