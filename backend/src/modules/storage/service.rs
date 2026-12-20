//! 通用文件存储服务:统一文件落盘、分片上传、哈希去重、Range 分段下载、CRDT 真源与业务解耦。
//! 存储层只关心文件本身(category/mime/size/hash),不绑定 task/wiki 等业务概念。
//! 业务侧的引用方式有两种:任务附件走关联表 `task_attachments`;
//! wiki 附件则把 `/api/v1/wiki/{images|files}/{id}/content` 直接写进正文,
//! 靠**扫正文与历史版本**判断是否还有人引用(见 `retention.rs`)。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, Utc};
use projecty_entity::storage_files;
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, Set, TransactionTrait};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use uuid::Uuid;

use super::retention;
use super::upload_staging as staging;
use super::upload_staging::normalize_declared_mime;

/// 文件存储错误
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("文件不存在: {0}")]
    NotFound(String),
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("存储读写失败：{0}")]
    Io(String),
}

/// storage.files 行视图
#[derive(Debug, Clone, Serialize)]
pub struct StorageFileView {
    pub id: Uuid,
    pub storage_path: String,
    pub category: String,
    pub original_name: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub sha256: String,
    pub ref_count: i32,
    pub uploaded_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// 公开读取入口返回的文件元数据 + 已打开的句柄
pub struct ContentFile {
    pub byte_size: u64,
    pub mime_type: String,
    pub etag: String,
    pub file: tokio::fs::File,
}

fn io_error(error: std::io::Error) -> StorageError {
    StorageError::Io(error.to_string())
}

/// 按 magic bytes 识别图片真实类型,防止改扩展名上传非图片内容
pub fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"%PDF") {
        Some("application/pdf")
    } else {
        None
    }
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/octet-stream" => "bin",
        _ => "bin",
    }
}

/// 通用文件的存储扩展名:取原始文件名最后一段扩展,白名单 [A-Za-z0-9]{1,12}
pub fn safe_extension(file_name: Option<&str>) -> String {
    let raw = file_name.and_then(|name| name.rsplit_once('.')).map(|(_, ext)| ext).unwrap_or("");
    if !raw.is_empty() && raw.len() <= 12 && raw.chars().all(|c| c.is_ascii_alphanumeric()) {
        raw.to_ascii_lowercase()
    } else {
        "bin".to_owned()
    }
}

/// 图片按嗅探结果定型(防改扩展名伪装);其他文件信任声明的 content_type
pub fn resolve_mime_and_ext(first_bytes: &[u8], declared: Option<&str>, file_name: Option<&str>) -> Result<(String, String), StorageError> {
    match sniff_image_mime(first_bytes) {
        Some(sniffed) => {
            // `application/octet-stream` = 客户端声明的是"未知类型"（典型来源：上传层
            // normalize_declared_mime 会把 image/* 降级成它，等这里靠 magic bytes 判定）。
            // 它不该被当作"声明了错误类型"来比对 —— 嗅探已经给出确凿结果，直接采用。
            let declared_is_unknown = declared.map(|d| d.to_ascii_lowercase().starts_with("application/octet-stream")).unwrap_or(false);
            if let Some(declared) = declared {
                let declared = declared.split(';').next().unwrap_or("").trim();
                if !declared.is_empty() && !declared_is_unknown && declared != sniffed && !declared.starts_with("image/") {
                    return Err(StorageError::InvalidInput(format!("文件内容与声明类型不符：声明 {declared}，实际 {sniffed}")));
                }
            }
            Ok((sniffed.to_owned(), extension_for(sniffed).to_owned()))
        }
        None => {
            let mime = normalize_declared_mime(declared);
            let ext = safe_extension(file_name);
            Ok((mime, ext))
        }
    }
}

/// 按主键 id 取文件视图。
pub async fn find_file_by_id(db: &DatabaseConnection, id: Uuid) -> Result<StorageFileView, StorageError> {
    let file = storage_files::Entity::find_by_id(id).one(db).await?.ok_or_else(|| StorageError::NotFound(id.to_string()))?;
    Ok(model_to_view(file))
}

/// 批量按 id 取文件视图:业务列表拼装 MIME/大小用(如附件列表)。返回 id → 视图,缺失 id 不在 map 中。
pub async fn find_files_by_ids(db: &DatabaseConnection, ids: &[Uuid]) -> Result<HashMap<Uuid, StorageFileView>, StorageError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let files = storage_files::Entity::find().filter(storage_files::Column::Id.is_in(ids.to_vec())).all(db).await?;
    Ok(files.into_iter().map(|file| (file.id, model_to_view(file))).collect())
}

fn model_to_view(file: storage_files::Model) -> StorageFileView {
    StorageFileView {
        id: file.id,
        storage_path: file.storage_path,
        category: file.category,
        original_name: file.original_name,
        mime_type: file.mime_type,
        byte_size: file.byte_size,
        sha256: file.sha256,
        ref_count: file.ref_count,
        uploaded_by: file.uploaded_by,
        created_at: file.created_at,
    }
}

/// 构造 object_key:UUIDv4 + 扩展名
pub fn make_object_key(extension: &str) -> String {
    format!("{}.{}", Uuid::new_v4(), extension)
}

/// 落盘+入库核心(连接泛化,不管理事务):嗅探 MIME → 哈希 → 去重 → rename 落盘 → 写 storage_files。
/// 调用方决定事务边界:单发上传自开事务;attachments 模块的上传/分片完成在各自业务事务内调用(category="task_attachment")。
#[allow(clippy::too_many_arguments)]
pub async fn persist_staged<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    staged_path: &Path,
    storage_root: &Path,
    category: &str,
    uploaded_by: Option<Uuid>,
    file_name: Option<&str>,
    content_type: Option<&str>,
    max_bytes: usize,
) -> Result<StorageFileView, StorageError> {
    // 读文件头 32 字节嗅探 MIME
    let mut head = vec![0u8; 32];
    let head_read = {
        let mut f = tokio::fs::File::open(staged_path).await.map_err(io_error)?;
        f.read(&mut head).await.map_err(io_error)?
    };
    head.truncate(head_read);
    let (mime, extension) = resolve_mime_and_ext(&head, content_type, file_name)?;

    // 计算 SHA-256
    let mut hasher = Sha256::new();
    let mut reader = tokio::fs::File::open(staged_path).await.map_err(io_error)?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut byte_size: u64 = 0;
    loop {
        let read = reader.read(&mut buffer).await.map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        byte_size += read as u64;
    }
    let sha256_hex = crate::common::hex_encode(&hasher.finalize());

    if byte_size > max_bytes as u64 {
        return Err(StorageError::InvalidInput(format!("文件大小不能超过 {} MB", max_bytes / 1024 / 1024)));
    }

    // 检查哈希去重
    if let Some(existing) = storage_files::Entity::find().filter(storage_files::Column::Sha256.eq(&sha256_hex)).one(conn).await? {
        // 哈希命中,直接返回现有记录(文件已存在磁盘)
        return Ok(model_to_view(existing));
    }

    let object_key = make_object_key(&extension);
    let display_name = staging::sanitize_file_name(file_name.unwrap_or("file"), "file");
    let storage_path = format!("{category}/{}/{}", Utc::now().format("%Y/%m"), object_key);

    // 先 rename 落盘,再写 storage_files:写盘失败时数据库行一并回滚,不留指向缺失文件的记录。
    tokio::fs::create_dir_all(storage_root.join(category)).await.map_err(io_error)?;
    let year_month = storage_root.join(format!("{category}/{}", Utc::now().format("%Y/%m")));
    tokio::fs::create_dir_all(&year_month).await.map_err(io_error)?;

    let final_path = storage_root.join(&storage_path);
    tokio::fs::rename(staged_path, &final_path).await.map_err(io_error)?;

    let file = storage_files::ActiveModel {
        id: Set(Uuid::now_v7()),
        storage_path: Set(storage_path),
        category: Set(category.to_owned()),
        original_name: Set(display_name),
        mime_type: Set(mime),
        byte_size: Set(byte_size as i64),
        sha256: Set(sha256_hex),
        ref_count: Set(0),
        uploaded_by: Set(uploaded_by),
        created_at: Set(Utc::now()),
        updated_at: Set(Utc::now()),
    };
    let inserted = file.insert(conn).await?;
    Ok(model_to_view(inserted))
}

/// 通用单发上传:暂存路径 → 哈希 → MIME → 落盘 → storage_files
#[allow(clippy::too_many_arguments)]
pub async fn upload_single(
    db: &DatabaseConnection,
    staged_path: &Path,
    storage_root: &Path,
    category: &str,
    uploaded_by: Option<Uuid>,
    file_name: Option<&str>,
    content_type: Option<&str>,
    max_bytes: usize,
) -> Result<StorageFileView, StorageError> {
    let txn = db.begin().await?;
    let result = persist_staged(&txn, staged_path, storage_root, category, uploaded_by, file_name, content_type, max_bytes).await;
    match result {
        Ok(view) => {
            txn.commit().await?;
            Ok(view)
        }
        Err(error) => {
            txn.rollback().await?;
            Err(error)
        }
    }
}

/// 公开读取入口:凭 storage_files.id → 打开磁盘文件 → 组装 ContentFile
pub async fn open_storage_content(db: &DatabaseConnection, file_id: Uuid, storage_root: &Path) -> Result<ContentFile, StorageError> {
    let file = storage_files::Entity::find_by_id(file_id).one(db).await?.ok_or_else(|| StorageError::NotFound(file_id.to_string()))?;
    let path = storage_root.join(&file.storage_path);
    let f = tokio::fs::File::open(&path).await.map_err(io_error)?;
    let byte_size = f.metadata().await.map_err(io_error)?.len();
    let etag = format!("\"{}\"", file.sha256);
    Ok(ContentFile {
        byte_size,
        mime_type: file.mime_type,
        etag,
        file: f,
    })
}

/// 增加 ref_count(业务关联时调用,同事务内)
pub async fn inc_ref<C: ConnectionTrait + Send + Sync>(conn: &C, file_id: Uuid) -> Result<(), StorageError> {
    let affected = storage_files::Entity::update_many()
        .col_expr(storage_files::Column::RefCount, Expr::col(storage_files::Column::RefCount).add(1))
        .filter(storage_files::Column::Id.eq(file_id))
        .exec(conn)
        .await?;
    if affected.rows_affected == 0 {
        return Err(StorageError::NotFound(file_id.to_string()));
    }
    Ok(())
}

/// 减少 ref_count(业务解绑/删除时调用,同事务内)
pub async fn dec_ref<C: ConnectionTrait + Send + Sync>(conn: &C, file_id: Uuid) -> Result<(), StorageError> {
    let affected = storage_files::Entity::update_many()
        .col_expr(storage_files::Column::RefCount, Expr::col(storage_files::Column::RefCount).sub(1))
        .filter(storage_files::Column::Id.eq(file_id))
        .filter(Expr::col(storage_files::Column::RefCount).gt(0))
        .exec(conn)
        .await?;
    if affected.rows_affected == 0 {
        return Err(StorageError::NotFound(file_id.to_string()));
    }
    Ok(())
}

/// 会被回收的类别:用户内容三类。其它类别不在列,避免误伤。
const SWEPT_CATEGORIES: [&str; 3] = ["image", "wiki_file", "task_attachment"];

/// 后台 GC:清理「没有任何地方引用」且已过 24h 宽限期的文件(物理删除 + 删除登记行)。
///
/// 判据(`referenced`)由调用方传入,本函数只负责执行 —— **判据与动作分离**,
/// 这样「判据算得对不对」可以被单独验证(见 `retention.rs`)。
/// 返回本轮处理掉的文件数(演习模式 = 判定数,真删 = 删成功的数)。
/// 单个文件删失败**只跳过它、不中断整轮** —— 一个撞上外键的倒霉文件不该让整轮回收作废。
pub async fn gc_unreferenced_orphans(db: &DatabaseConnection, storage_root: &Path, referenced: &HashSet<Uuid>, dry_run: bool) -> Result<usize, StorageError> {
    let cutoff = Utc::now() - chrono::Duration::hours(24);
    let expired = storage_files::Entity::find()
        .filter(storage_files::Column::Category.is_in(SWEPT_CATEGORIES))
        .filter(storage_files::Column::UpdatedAt.lt(cutoff))
        .all(db)
        .await?;
    let mut orphans = 0usize;
    for file in expired {
        if referenced.contains(&file.id) {
            continue;
        }
        // 演习模式:只报告,不落盘也不删行 —— 用于上线首轮核对「会不会删错」。
        if dry_run {
            orphans += 1;
            tracing::info!(
                file_id = %file.id,
                category = %file.category,
                name = %file.original_name,
                "GC 演习(未删):该附件无任何引用,正式运行时会删除"
            );
            continue;
        }
        // ⚠️ **先删登记行、再删磁盘文件**。
        // 反过来的话,一旦删行失败(扫描之后又被并发引用、撞上外键 23503),
        // 就会留下「行还在、文件已没」的断链,用户在界面上点到就是个坏链接。
        // 这个顺序最多留下一个「无主文件」(磁盘垃圾),不会产生断链。
        if let Err(error) = storage_files::Entity::delete_by_id(file.id).exec(db).await {
            tracing::warn!(
                file_id = %file.id,
                ?error,
                "GC 跳过:删除登记行失败(多半是扫描后被并发引用),下轮再看"
            );
            continue;
        }
        let disk_path = storage_root.join(&file.storage_path);
        if let Err(error) = tokio::fs::remove_file(&disk_path).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                file_id = %file.id,
                path = %disk_path.display(),
                ?error,
                "GC:登记行已删,但磁盘文件没删掉,留下一个无主文件"
            );
        }
        orphans += 1;
        tracing::info!(
            file_id = %file.id,
            category = %file.category,
            name = %file.original_name,
            "GC 清理无引用附件"
        );
    }
    Ok(orphans)
}

/// 后台 GC 统一入口(main.rs 周期任务调用):无引用附件物理清理。
///(附件分片会话的过期回收由 attachments 模块自己的 gc 负责。)
///
/// ⚠️ **fail-closed**:引用集合算不出来时**跳过**清理,而不是「当作没人引用」照删 ——
/// 少删只是没清干净(等于现状),误删是用户数据丢失,两者代价不对等。
///
/// `dry_run`(默认 true,见 `PROJECTY_GC_DRY_RUN`):只写日志、不删文件 ——
/// 上线首轮先看日志确认判据没误伤,再关掉它开始真删。
pub async fn gc_storage(db: &DatabaseConnection, storage_root: &Path, dry_run: bool) -> Result<(), StorageError> {
    match retention::collect_referenced_file_ids(db).await {
        Ok(referenced) => {
            let orphans = gc_unreferenced_orphans(db, storage_root, &referenced, dry_run).await?;
            if orphans > 0 {
                if dry_run {
                    tracing::warn!("GC 演习模式:本轮判定 {} 个附件无引用,**未删除**(要真删请把 PROJECTY_GC_DRY_RUN 设为 0)", orphans);
                } else {
                    tracing::info!("GC 本轮清理无引用附件完成,共 {} 个", orphans);
                }
            }
        }
        Err(error) => {
            tracing::warn!(?error, "引用集合计算失败,本轮跳过附件回收(fail-closed)");
        }
    }
    Ok(())
}
