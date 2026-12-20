//! 任务附件:图片与普通文件写入本地磁盘、按不可猜的 object_key 公开读取、软删除与审计。
//! 大文件走分片上传(init/分片/complete),按文件指纹断点续传;下载流式输出并支持 Range 分段。
use std::{collections::HashMap, path::Path};

use chrono::{DateTime, Utc};
use projecty_entity::{attachment_upload_chunks, attachment_upload_sessions, task_attachments, tasks, users};
use sea_orm::sea_query::Expr;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    http::extractors::CurrentUser,
    modules::{
        storage::{service as storage, upload_staging as staging},
        tasks::service::user_can_read_project,
    },
};
// 与 storage 共享的上传机制已收口到 storage::upload_staging;以下名字原属本模块公开接口,原样 re-export 保持调用方不变。
pub use crate::modules::storage::upload_staging::{RangeParse, parse_range_header, valid_object_key};

/// 任务附件写入通用存储层时的类别:路径首段,永不纳入 GC(设计文档 §12:附件有业务关联)。
const STORAGE_CATEGORY: &str = "task_attachment";

/// storage 层错误映射为附件业务错误:NotFound 统一按附件不存在,其余按类型透传。
fn storage_error(error: storage::StorageError) -> AttachmentError {
    match error {
        storage::StorageError::NotFound(_) => AttachmentError::NotFound,
        storage::StorageError::InvalidInput(message) => AttachmentError::InvalidInput(message),
        storage::StorageError::Database(error) => AttachmentError::Database(error),
        storage::StorageError::Io(message) => AttachmentError::Io(message),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AttachmentError {
    #[error("附件或任务不存在")]
    NotFound,
    #[error("上传会话不存在或已过期")]
    SessionNotFound,
    #[error("没有当前任务的操作权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("附件存储读写失败：{0}")]
    Io(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct AttachmentView {
    pub id: Uuid,
    pub task_id: Uuid,
    pub comment_id: Option<Uuid>,
    pub file_name: String,
    pub object_key: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub uploader_id: Uuid,
    pub uploader_name: String,
    pub url: String,
    pub created_at: DateTime<Utc>,
}

/// 分片上传会话视图:received_chunks 升序,客户端据此跳过已传分片完成断点续传。
#[derive(Debug, Clone, Serialize)]
pub struct UploadSessionView {
    pub upload_id: Uuid,
    pub status: String,
    pub chunk_size: i64,
    pub total_bytes: i64,
    pub total_chunks: i64,
    pub received_chunks: Vec<i64>,
}

fn io_error(error: std::io::Error) -> AttachmentError {
    AttachmentError::Io(error.to_string())
}

/// 业务行 object_key 始终新生成:哈希去重命中时多行共享同一 storage_path,
/// object_key 仅作公开访问凭证(表上有唯一约束),不再与物理文件名绑定。
/// 读取走 file_id → storage_path,与 object_key 无关。
fn fresh_object_key(storage_path: &str) -> String {
    storage::make_object_key(storage_path.rsplit('.').next().unwrap_or("bin"))
}

/// MIME/大小不再落业务表(000037 起),拼装视图时由 storage_files 视图传入。
fn view_from(model: task_attachments::Model, uploader_name: String, mime_type: String, byte_size: i64) -> AttachmentView {
    AttachmentView {
        url: format!("/attachments/{}/content", model.object_key),
        id: model.id,
        task_id: model.task_id,
        comment_id: model.comment_id,
        file_name: model.file_name,
        object_key: model.object_key,
        mime_type,
        byte_size,
        uploader_id: model.uploader_id,
        uploader_name,
        created_at: model.created_at,
    }
}

async fn find_task(db: &DatabaseConnection, task_key: &str) -> Result<tasks::Model, AttachmentError> {
    tasks::Entity::find()
        .filter(tasks::Column::TaskKey.eq(task_key))
        .filter(tasks::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AttachmentError::NotFound)
}

async fn attachment_audit<C: sea_orm::ConnectionTrait + Send + Sync>(
    conn: &C,
    current_user: &CurrentUser,
    task: &tasks::Model,
    inserted: &task_attachments::Model,
    stored: &storage::StorageFileView,
) -> Result<(), sea_orm::DbErr> {
    crate::modules::audit::writer::insert(
        conn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "attachment",
            action: "upload".to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: "attachment".to_owned(),
            target_id: Some(inserted.id),
            summary: format!("上传任务附件：{}", task.task_key),
            diff: Some(serde_json::json!({
                "file_name": inserted.file_name.clone(),
                "mime_type": stored.mime_type.clone(),
                "byte_size": stored.byte_size,
            })),
            snapshot: None,
            output_snapshot: serde_json::to_value(inserted).ok(),
            result: None,
        },
    )
    .await?;
    Ok(())
}

async fn attachment_view_by_id(db: &DatabaseConnection, attachment_id: Uuid) -> Result<AttachmentView, AttachmentError> {
    let attachment = task_attachments::Entity::find_by_id(attachment_id)
        .filter(task_attachments::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AttachmentError::NotFound)?;
    let uploader = users::Entity::find_by_id(attachment.uploader_id).one(db).await?.ok_or(AttachmentError::NotFound)?;
    let file = storage::find_file_by_id(db, attachment.file_id).await.map_err(storage_error)?;
    Ok(view_from(attachment, uploader.display_name, file.mime_type, file.byte_size))
}

/// 会话作废:状态改 aborted 并删除暂存目录(行保留,由过期清理统一回收)。
async fn discard_session(db: &DatabaseConnection, session: &attachment_upload_sessions::Model, upload_dir: &Path) {
    let mut active: attachment_upload_sessions::ActiveModel = session.clone().into();
    active.status = Set("aborted".to_owned());
    active.updated_at = Set(Utc::now());
    if let Err(error) = active.update(db).await {
        tracing::warn!(?error, "discard upload session failed");
    }
    staging::cleanup_staging(upload_dir, session.id).await;
}

/// 仅活动时间刷新:失败不影响分片上传本身。
async fn touch_session(db: &DatabaseConnection, upload_id: Uuid) {
    if let Err(error) = attachment_upload_sessions::Entity::update_many()
        .col_expr(attachment_upload_sessions::Column::UpdatedAt, Expr::value(Utc::now()))
        .filter(attachment_upload_sessions::Column::Id.eq(upload_id))
        .exec(db)
        .await
    {
        tracing::warn!(?error, "touch upload session failed");
    }
}

async fn load_owned_session(db: &DatabaseConnection, current_user: &CurrentUser, upload_id: Uuid) -> Result<attachment_upload_sessions::Model, AttachmentError> {
    let session = attachment_upload_sessions::Entity::find_by_id(upload_id).one(db).await?.ok_or(AttachmentError::SessionNotFound)?;
    // 他人会话不区分不存在与无权限,统一按不存在处理,避免会话 id 探测。
    if session.uploader_id != current_user.user_id {
        return Err(AttachmentError::SessionNotFound);
    }
    Ok(session)
}

async fn session_view(db: &DatabaseConnection, session: attachment_upload_sessions::Model) -> Result<UploadSessionView, AttachmentError> {
    let received = attachment_upload_chunks::Entity::find()
        .filter(attachment_upload_chunks::Column::SessionId.eq(session.id))
        .order_by_asc(attachment_upload_chunks::Column::ChunkIndex)
        .all(db)
        .await?
        .into_iter()
        .map(|row| row.chunk_index as i64)
        .collect();
    let total_chunks = staging::total_chunks_of(session.total_bytes, session.chunk_size);
    Ok(UploadSessionView {
        upload_id: session.id,
        status: session.status,
        chunk_size: session.chunk_size,
        total_bytes: session.total_bytes,
        total_chunks,
        received_chunks: received,
    })
}

/// 机会式清理:超过 24h 无活动的会话删除暂存目录与全部行,避免磁盘与表无限膨胀。
async fn purge_stale_sessions(db: &DatabaseConnection, upload_dir: &Path) {
    let cutoff = Utc::now() - chrono::Duration::hours(staging::SESSION_STALE_AFTER_HOURS);
    let stale = match attachment_upload_sessions::Entity::find()
        .filter(attachment_upload_sessions::Column::UpdatedAt.lt(cutoff))
        .all(db)
        .await
    {
        Ok(rows) if !rows.is_empty() => rows,
        Ok(_) => return,
        Err(error) => {
            tracing::warn!(?error, "query stale upload sessions failed");
            return;
        }
    };
    let ids: Vec<Uuid> = stale.iter().map(|session| session.id).collect();
    for session in &stale {
        staging::cleanup_staging(upload_dir, session.id).await;
    }
    if let Err(error) = attachment_upload_chunks::Entity::delete_many()
        .filter(attachment_upload_chunks::Column::SessionId.is_in(ids.clone()))
        .exec(db)
        .await
    {
        tracing::warn!(?error, "delete stale upload chunks failed");
    }
    if let Err(error) = attachment_upload_sessions::Entity::delete_many()
        .filter(attachment_upload_sessions::Column::Id.is_in(ids))
        .exec(db)
        .await
    {
        tracing::warn!(?error, "delete stale upload sessions failed");
    }
}

// ---- 分片上传会话 ----

pub struct InitUploadInput {
    pub file_name: String,
    pub mime_type: Option<String>,
    pub total_bytes: i64,
    pub client_file_key: String,
    pub client_sha256: Option<String>,
}

/// 建立上传会话。同 uploader+task+文件指纹的 active 会话直接复用(断点续传),
/// 文件大小变化说明换了内容,作废旧会话后新建。chunk_size 由服务端统一下发。
pub async fn init_upload(
    db: &DatabaseConnection,
    current_user: &CurrentUser,
    task_key: &str,
    input: InitUploadInput,
    upload_dir: &Path,
    max_bytes: usize,
    chunk_bytes: usize,
) -> Result<UploadSessionView, AttachmentError> {
    let task = find_task(db, task_key).await?;
    if !user_can_read_project(db, current_user, task.project_id).await? {
        return Err(AttachmentError::Forbidden);
    }
    if let Err(message) = staging::validate_init_input(input.total_bytes, max_bytes, &input.client_file_key, &input.file_name, input.client_sha256.as_deref()) {
        return Err(AttachmentError::InvalidInput(message));
    }
    purge_stale_sessions(db, upload_dir).await;
    let existing = attachment_upload_sessions::Entity::find()
        .filter(attachment_upload_sessions::Column::UploaderId.eq(current_user.user_id))
        .filter(attachment_upload_sessions::Column::TaskId.eq(task.id))
        .filter(attachment_upload_sessions::Column::ClientFileKey.eq(input.client_file_key.as_str()))
        .filter(attachment_upload_sessions::Column::Status.eq("active"))
        .order_by_desc(attachment_upload_sessions::Column::CreatedAt)
        .one(db)
        .await?;
    if let Some(session) = existing {
        if session.total_bytes == input.total_bytes {
            return session_view(db, session).await;
        }
        discard_session(db, &session, upload_dir).await;
    }
    let now = Utc::now();
    let session = attachment_upload_sessions::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_id: Set(task.id),
        uploader_id: Set(current_user.user_id),
        client_file_key: Set(input.client_file_key),
        file_name: Set(input.file_name.chars().take(200).collect()),
        // init 阶段同样校验声明的 content_type,超长回退 octet-stream,避免超 VARCHAR(64) 报数据库错误。
        declared_mime: Set(Some(staging::normalize_declared_mime(input.mime_type.as_deref()))),
        total_bytes: Set(input.total_bytes),
        chunk_size: Set(chunk_bytes as i64),
        status: Set("active".to_owned()),
        attachment_id: Set(None),
        client_sha256: Set(input.client_sha256),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await?;
    tokio::fs::create_dir_all(staging::staging_dir(upload_dir, session.id)).await.map_err(io_error)?;
    session_view(db, session).await
}

/// 接收单个分片:校验长度与可选 sha256 后落盘,再记回执。
/// 文件先写、回执后入账:中途崩溃时 resume 报缺该分片,客户端重传即可自愈。
pub async fn upload_chunk(
    db: &DatabaseConnection,
    current_user: &CurrentUser,
    upload_id: Uuid,
    index: i32,
    bytes: &[u8],
    checksum: Option<&str>,
    upload_dir: &Path,
) -> Result<UploadSessionView, AttachmentError> {
    let session = load_owned_session(db, current_user, upload_id).await?;
    if session.status != "active" {
        return Err(AttachmentError::SessionNotFound);
    }
    if index < 0 || index as i64 >= staging::total_chunks_of(session.total_bytes, session.chunk_size) {
        return Err(AttachmentError::InvalidInput("分片序号超出范围".to_owned()));
    }
    if bytes.len() as i64 != staging::chunk_expected_size(session.total_bytes, session.chunk_size, index as i64) {
        return Err(AttachmentError::InvalidInput("分片大小与会话不一致".to_owned()));
    }
    if let Some(checksum) = checksum
        && (!staging::valid_sha256(checksum) || crate::common::hex_encode(&Sha256::digest(bytes)) != checksum)
    {
        return Err(AttachmentError::InvalidInput("分片校验失败，请重试该分片".to_owned()));
    }
    let dir = staging::staging_dir(upload_dir, session.id);
    staging::write_part(&dir, index, bytes).await.map_err(io_error)?;
    let received = attachment_upload_chunks::Entity::find_by_id((session.id, index)).one(db).await?;
    if received.is_none() {
        attachment_upload_chunks::ActiveModel {
            session_id: Set(session.id),
            chunk_index: Set(index),
            received_at: Set(Utc::now()),
        }
        .insert(db)
        .await?;
    }
    touch_session(db, session.id).await;
    session_view(db, session).await
}

/// 查询会话状态:断点续传时客户端据此获取已收分片列表。
pub async fn upload_session_state(db: &DatabaseConnection, current_user: &CurrentUser, upload_id: Uuid) -> Result<UploadSessionView, AttachmentError> {
    let session = load_owned_session(db, current_user, upload_id).await?;
    session_view(db, session).await
}

/// 完成上传:以磁盘为准核对全部分片,拼接为完整文件后落库 + 审计。
/// 条件认领会话保证幂等:并发/重复 complete 只有一个赢家,输者返回赢家的附件。
pub async fn complete_upload(db: &DatabaseConnection, current_user: &CurrentUser, upload_id: Uuid, upload_dir: &Path) -> Result<AttachmentView, AttachmentError> {
    let session = load_owned_session(db, current_user, upload_id).await?;
    if session.status == "completed" {
        return match session.attachment_id {
            Some(attachment_id) => attachment_view_by_id(db, attachment_id).await,
            None => Err(AttachmentError::SessionNotFound),
        };
    }
    if session.status != "active" {
        return Err(AttachmentError::InvalidInput("上传会话已中止".to_owned()));
    }
    // init 之后任务可能被删或权限被收,complete 时重新校验。
    let task = tasks::Entity::find_by_id(session.task_id)
        .filter(tasks::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AttachmentError::NotFound)?;
    if !user_can_read_project(db, current_user, task.project_id).await? {
        return Err(AttachmentError::Forbidden);
    }
    let dir = staging::staging_dir(upload_dir, session.id);
    // 逐片核对磁盘(而非仅看回执):崩溃产生的“有行无文件”也能被发现。
    let missing = staging::find_missing_parts(&dir, session.total_bytes, session.chunk_size).await;
    if !missing.is_empty() {
        return Err(AttachmentError::InvalidInput(format!("分片缺失或不完整：{missing:?}")));
    }
    // 拼接分片并计算整文件 sha256(供 client_sha256 比对;MIME 嗅探由 persist_staged 内部做)。
    let (assembled, sha256_hex) = staging::assemble_parts(&dir, staging::total_chunks_of(session.total_bytes, session.chunk_size))
        .await
        .map_err(io_error)?;
    if session.client_sha256.as_deref().is_some_and(|expected| expected != sha256_hex) {
        // 整文件校验失败:指纹碰撞或分片错乱,作废会话让客户端重新上传。
        discard_session(db, &session, upload_dir).await;
        return Err(AttachmentError::InvalidInput("文件校验失败，请重新上传".to_owned()));
    }
    let display_name = staging::sanitize_file_name(&session.file_name, "image");
    let now = Utc::now();
    let txn = db.begin().await?;
    let claim = attachment_upload_sessions::Entity::update_many()
        .col_expr(attachment_upload_sessions::Column::Status, Expr::value("completed"))
        .filter(attachment_upload_sessions::Column::Id.eq(session.id))
        .filter(attachment_upload_sessions::Column::Status.eq("active"))
        .exec(&txn)
        .await?;
    if claim.rows_affected == 0 {
        txn.rollback().await?;
        let refreshed = attachment_upload_sessions::Entity::find_by_id(session.id).one(db).await?.ok_or(AttachmentError::SessionNotFound)?;
        return match refreshed.attachment_id {
            Some(attachment_id) => attachment_view_by_id(db, attachment_id).await,
            None => Err(AttachmentError::SessionNotFound),
        };
    }
    // 认领成功:同事务内经 storage 层落盘登记(含哈希去重),写盘失败时认领一并回滚。
    // 大小上限在 init 已按 total_bytes 校验,这里不再重复(传 usize::MAX)。
    let stored = storage::persist_staged(
        &txn,
        &assembled,
        upload_dir,
        STORAGE_CATEGORY,
        Some(current_user.user_id),
        Some(&session.file_name),
        session.declared_mime.as_deref(),
        usize::MAX,
    )
    .await
    .map_err(storage_error)?;
    storage::inc_ref(&txn, stored.id).await.map_err(storage_error)?;
    let attachment = task_attachments::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_id: Set(task.id),
        comment_id: Set(None),
        uploader_id: Set(current_user.user_id),
        file_id: Set(stored.id),
        file_name: Set(display_name),
        object_key: Set(fresh_object_key(&stored.storage_path)),
        created_at: Set(now),
        deleted_at: Set(None),
    };
    let inserted = attachment.insert(&txn).await?;
    attachment_audit(&txn, current_user, &task, &inserted, &stored).await?;
    attachment_upload_sessions::Entity::update_many()
        .col_expr(attachment_upload_sessions::Column::AttachmentId, Expr::value(inserted.id))
        .filter(attachment_upload_sessions::Column::Id.eq(session.id))
        .exec(&txn)
        .await?;
    txn.commit().await?;
    staging::cleanup_staging(upload_dir, session.id).await;
    let uploader = users::Entity::find_by_id(current_user.user_id).one(db).await?.ok_or(AttachmentError::NotFound)?;
    Ok(view_from(inserted, uploader.display_name, stored.mime_type, stored.byte_size))
}

/// 放弃上传:作废会话并清理暂存分片。
pub async fn abort_upload(db: &DatabaseConnection, current_user: &CurrentUser, upload_id: Uuid, upload_dir: &Path) -> Result<(), AttachmentError> {
    let session = load_owned_session(db, current_user, upload_id).await?;
    if session.status == "active" {
        discard_session(db, &session, upload_dir).await;
    }
    Ok(())
}

// ---- 读取与分段下载 ----

/// 公开读取入口返回的文件元数据 + 已打开的句柄,供 handler 组装 200/206 响应。
pub struct ContentFile {
    pub byte_size: u64,
    pub mime_type: String,
    pub file_name: String,
    pub etag: String,
    pub file: tokio::fs::File,
}

/// 公开读取入口:仅凭库中存在且未软删的 object_key 命中,内容经 file_id → storage_files 打开。
/// 文件名以业务行为准(下载时的 Content-Disposition),MIME/etag 用 storage 的嗅探与哈希结果。
pub async fn open_content(db: &DatabaseConnection, object_key: &str, upload_dir: &Path) -> Result<ContentFile, AttachmentError> {
    if !valid_object_key(object_key) {
        return Err(AttachmentError::NotFound);
    }
    let attachment = task_attachments::Entity::find()
        .filter(task_attachments::Column::ObjectKey.eq(object_key))
        .filter(task_attachments::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AttachmentError::NotFound)?;
    let content = storage::open_storage_content(db, attachment.file_id, upload_dir).await.map_err(storage_error)?;
    Ok(ContentFile {
        byte_size: content.byte_size,
        mime_type: content.mime_type,
        file_name: attachment.file_name,
        etag: content.etag,
        file: content.file,
    })
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<Vec<AttachmentView>, AttachmentError> {
    let task = find_task(db, task_key).await?;
    if !user_can_read_project(db, current_user, task.project_id).await? {
        return Err(AttachmentError::Forbidden);
    }
    let rows = task_attachments::Entity::find()
        .filter(task_attachments::Column::TaskId.eq(task.id))
        .filter(task_attachments::Column::DeletedAt.is_null())
        .order_by_asc(task_attachments::Column::CreatedAt)
        .find_also_related(users::Entity)
        .all(db)
        .await?;
    let files = storage::find_files_by_ids(db, &rows.iter().map(|(attachment, _)| attachment.file_id).collect::<Vec<_>>())
        .await
        .map_err(storage_error)?;
    Ok(rows
        .into_iter()
        .filter_map(|(attachment, uploader)| {
            let file = files.get(&attachment.file_id)?;
            Some(view_from(attachment, uploader?.display_name, file.mime_type.clone(), file.byte_size))
        })
        .collect())
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, reason: Option<String>) -> Result<(), AttachmentError> {
    let attachment = task_attachments::Entity::find_by_id(id)
        .filter(task_attachments::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AttachmentError::NotFound)?;
    let task = tasks::Entity::find_by_id(attachment.task_id).one(db).await?.ok_or(AttachmentError::NotFound)?;
    if !user_can_read_project(db, current_user, task.project_id).await? {
        return Err(AttachmentError::Forbidden);
    }
    if attachment.uploader_id != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(AttachmentError::Forbidden);
    }
    let now = Utc::now();
    let mut active: task_attachments::ActiveModel = attachment.clone().into();
    active.deleted_at = Set(Some(now));
    let txn = db.begin().await?;
    active.update(&txn).await?;
    crate::modules::audit::writer::insert(
        &txn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "attachment",
            action: "delete".to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: "attachment".to_owned(),
            target_id: Some(attachment.id),
            summary: format!("删除任务附件：{}", task.task_key),
            diff: Some(serde_json::json!({ "reason": reason })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    // 释放存储层引用:计数异常不阻断删除动作,只记告警(task_attachment 永不 GC,无泄漏风险)。
    if let Err(error) = storage::dec_ref(&txn, attachment.file_id).await {
        tracing::warn!(?error, file_id = %attachment.file_id, attachment_id = %attachment.id, "dec_ref on attachment delete failed");
    }
    txn.commit().await?;
    Ok(())
}

/// 评论创建时关联附件:仅允许本人上传、同任务且尚未关联的附件。
pub async fn link_to_comment<C: ConnectionTrait + Send + Sync>(conn: &C, actor_user_id: Uuid, task_id: Uuid, comment_id: Uuid, attachment_ids: &[Uuid]) -> Result<(), AttachmentError> {
    for id in attachment_ids {
        let attachment = task_attachments::Entity::find_by_id(*id)
            .filter(task_attachments::Column::DeletedAt.is_null())
            .one(conn)
            .await?
            .ok_or_else(|| AttachmentError::InvalidInput(format!("附件不存在：{id}")))?;
        if attachment.task_id != task_id {
            return Err(AttachmentError::InvalidInput("附件不属于当前任务，无法关联到评论".to_owned()));
        }
        if attachment.uploader_id != actor_user_id {
            return Err(AttachmentError::InvalidInput("只能关联自己上传的附件".to_owned()));
        }
        if attachment.comment_id.is_some() {
            return Err(AttachmentError::InvalidInput(format!("附件已被其他评论使用：{id}")));
        }
        let mut active: task_attachments::ActiveModel = attachment.into();
        active.comment_id = Set(Some(comment_id));
        active.update(conn).await?;
    }
    Ok(())
}

/// 批量取多个评论的附件视图(评论列表/创建响应共用)。
pub async fn views_for_comments(db: &DatabaseConnection, comment_ids: &[Uuid]) -> Result<HashMap<Uuid, Vec<AttachmentView>>, AttachmentError> {
    let mut result: HashMap<Uuid, Vec<AttachmentView>> = HashMap::new();
    if comment_ids.is_empty() {
        return Ok(result);
    }
    let rows = task_attachments::Entity::find()
        .filter(task_attachments::Column::CommentId.is_in(comment_ids.to_vec()))
        .filter(task_attachments::Column::DeletedAt.is_null())
        .order_by_asc(task_attachments::Column::CreatedAt)
        .find_also_related(users::Entity)
        .all(db)
        .await?;
    let files = storage::find_files_by_ids(db, &rows.iter().map(|(attachment, _)| attachment.file_id).collect::<Vec<_>>())
        .await
        .map_err(storage_error)?;
    for (attachment, uploader) in rows {
        let comment_id = attachment.comment_id;
        let Some(file) = files.get(&attachment.file_id) else {
            continue;
        };
        let view = view_from(attachment, uploader.map(|user| user.display_name).unwrap_or_default(), file.mime_type.clone(), file.byte_size);
        if let Some(comment_id) = comment_id {
            result.entry(comment_id).or_default().push(view);
        }
    }
    Ok(result)
}
