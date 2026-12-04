//! 任务评论查询、创建和逻辑删除服务。
use chrono::{DateTime, Utc};
use projecty_entity::{projects, task_comments, tasks, users};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, Statement, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

use crate::{
    http::extractors::CurrentUser,
    modules::attachments::service::{self as attachment_service, AttachmentError, AttachmentView},
    modules::notifications::service as notification_service,
    modules::tasks::service::user_can_read_project,
};

#[derive(Debug, thiserror::Error)]
pub enum CommentError {
    #[error("任务或评论不存在")]
    NotFound,
    #[error("没有当前任务的操作权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

fn attachment_error(error: AttachmentError) -> CommentError {
    match error {
        AttachmentError::Database(db_error) => CommentError::Database(db_error),
        other => CommentError::InvalidInput(other.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateCommentRequest {
    pub body: String,
    pub attachment_ids: Option<Vec<Uuid>>,
}
#[derive(Debug, Deserialize)]
pub struct DeleteCommentRequest {
    pub reason: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct CommentView {
    pub id: Uuid,
    pub task_id: Uuid,
    pub author_id: Uuid,
    pub author_name: String,
    pub body: String,
    pub attachments: Vec<AttachmentView>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

/// 评论分页响应：`items` 按时间**倒序**（最新在前），`has_more` = 还有更早的评论。
/// 网页端展示时反转成「旧→新」，MCP 直接按页翻。
#[derive(Debug, Serialize)]
pub struct CommentListResponse {
    pub items: Vec<CommentView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, page: u64, page_size: u64) -> Result<CommentListResponse, CommentError> {
    let task = find_task(db, task_key).await?;
    require_read(db, current_user, task.project_id).await?;
    let page = page.max(1);
    let page_size = page_size.clamp(1, 100);
    let total = task_comments::Entity::find()
        .filter(task_comments::Column::TaskId.eq(task.id))
        .filter(task_comments::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    let rows = task_comments::Entity::find()
        .filter(task_comments::Column::TaskId.eq(task.id))
        .filter(task_comments::Column::DeletedAt.is_null())
        .order_by_desc(task_comments::Column::CreatedAt)
        .offset(((page - 1) * page_size) as u64)
        .limit(page_size + 1)
        .find_also_related(users::Entity)
        .all(db)
        .await?;
    let has_more = rows.len() > page_size as usize;
    let rows = rows.into_iter().take(page_size as usize).collect::<Vec<_>>();
    let mut views: Vec<CommentView> = rows
        .into_iter()
        .filter_map(|(comment, author)| {
            author.map(|u| CommentView {
                id: comment.id,
                task_id: comment.task_id,
                author_id: comment.author_id,
                author_name: u.display_name,
                body: comment.body,
                attachments: Vec::new(),
                created_at: comment.created_at,
                updated_at: comment.updated_at,
                deleted_at: comment.deleted_at,
            })
        })
        .collect();
    let comment_ids: Vec<Uuid> = views.iter().map(|view| view.id).collect();
    let by_comment = attachment_service::views_for_comments(db, &comment_ids).await.map_err(attachment_error)?;
    for view in &mut views {
        if let Some(attachments) = by_comment.get(&view.id) {
            view.attachments = attachments.clone();
        }
    }
    Ok(CommentListResponse {
        items: views,
        page,
        page_size,
        has_more,
        total,
    })
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: CreateCommentRequest) -> Result<CommentView, CommentError> {
    let task = find_task(db, task_key).await?;
    require_read(db, current_user, task.project_id).await?;
    let body = required_body(request.body)?;
    let author = users::Entity::find_by_id(current_user.user_id).one(db).await?.ok_or(CommentError::NotFound)?;
    let project = projects::Entity::find_by_id(task.project_id).one(db).await?.ok_or(CommentError::NotFound)?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let comment = task_comments::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_id: Set(task.id),
        author_id: Set(current_user.user_id),
        body: Set(body.clone()),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&txn)
    .await?;
    // ── 评论通知 ─────────────────────────────────────────────────────
    // ⚠️ 顺序很重要：**先算 @提及**，因为它决定「谁收提及、谁收评论」。
    //
    // 2026-10-12 修的一个洞：原来先按 `KIND_COMMENTED` 通知 `task_audience`，再把
    // 「已收到评论通知的人」从 @提及里排除。结果 —— 负责人 / 创建人 / 评审人被别人
    // 在评论里 @到时，**只会收到「评论了」，永远收不到「提及你」**。而运行器只认
    // `mentioned`（「评论」是纯 FYI，不进 agent 通道，见
    // `agent_channel::service::actionable_notification`）⇒ 评论里 @我 会**静默丢掉**。
    // 所以方向反过来：**被 @ 到的人走「提及」，其余人走「评论」**。
    let mentions = extract_mentions(&body);
    let mentioned_ids: Vec<Uuid> = if mentions.is_empty() {
        Vec::new()
    } else {
        let member_names = project_member_names(db, task.project_id).await?;
        mentions.iter().filter_map(|name| member_names.get(name).copied()).filter(|id| *id != current_user.user_id).collect()
    };

    // @提及：名字精确匹配项目直接成员。被 @ 到的人**只收这一条**（下面不再收「评论」）。
    if !mentioned_ids.is_empty() {
        notification_service::notify(
            &txn,
            &mentioned_ids,
            current_user,
            &author.display_name,
            &task,
            &project.project_key,
            notification_service::KIND_MENTIONED,
            format!("{} 在 {}「{}」中提及你", author.display_name, task.task_key, task.title),
        )
        .await?;
    }

    // 评论通知负责人、创建人、评审人（`notify` 内部再排除评论作者、并按人去重）。
    // ⚠️ 已经因为 @ 收到提及的人要从这里**减掉**，否则同一条评论给同一个人发两条。
    // ⚠️ 收件人为空时也**照常调用**：`notify` 里的 webhook 是按**事件名**投递的，跟收件人
    //    无关（收件人为空只影响站内 / 邮件）。提前 return 会让「有人评论了任务」这条
    //    webhook 静默消失 —— 那是订阅了 `task.commented` 的外部系统在等的东西。
    let commented_ids: Vec<Uuid> = notification_service::task_audience(&task).into_iter().filter(|id| !mentioned_ids.contains(id)).collect();
    notification_service::notify(
        &txn,
        &commented_ids,
        current_user,
        &author.display_name,
        &task,
        &project.project_key,
        notification_service::KIND_COMMENTED,
        format!("{} 评论了 {}「{}」", author.display_name, task.task_key, task.title),
    )
    .await?;
    crate::modules::audit::writer::insert(
        &txn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "comment",
            action: "comment_created".to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: "comment".to_owned(),
            target_id: Some(comment.id),
            summary: format!("添加任务评论：{}", task.task_key),
            diff: Some(json!({"body": body})),
            snapshot: None,
            output_snapshot: serde_json::to_value(&comment).ok(),
            result: None,
        },
    )
    .await?;
    let attachment_ids = request.attachment_ids.unwrap_or_default();
    if !attachment_ids.is_empty() {
        attachment_service::link_to_comment(&txn, current_user.user_id, task.id, comment.id, &attachment_ids)
            .await
            .map_err(attachment_error)?;
    }
    txn.commit().await?;
    let by_comment = attachment_service::views_for_comments(db, &[comment.id]).await.map_err(attachment_error)?;
    Ok(CommentView {
        id: comment.id,
        task_id: comment.task_id,
        author_id: comment.author_id,
        author_name: author.display_name,
        body: comment.body,
        attachments: by_comment.get(&comment.id).cloned().unwrap_or_default(),
        created_at: comment.created_at,
        updated_at: comment.updated_at,
        deleted_at: comment.deleted_at,
    })
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, request: DeleteCommentRequest) -> Result<(), CommentError> {
    let comment = task_comments::Entity::find_by_id(id)
        .filter(task_comments::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(CommentError::NotFound)?;
    let task = tasks::Entity::find_by_id(comment.task_id).one(db).await?.ok_or(CommentError::NotFound)?;
    require_read(db, current_user, task.project_id).await?;
    if comment.author_id != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(CommentError::Forbidden);
    }
    let now = Utc::now();
    let mut active: task_comments::ActiveModel = comment.clone().into();
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.delete_reason = Set(request.reason.clone());
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    active.update(&txn).await?;
    crate::modules::audit::writer::insert(
        &txn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "comment",
            action: "comment_deleted".to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: "comment".to_owned(),
            target_id: Some(comment.id),
            summary: format!("删除任务评论：{}", task.task_key),
            diff: Some(json!({"reason": request.reason, "deleted_at": now})),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

async fn find_task(db: &DatabaseConnection, key: &str) -> Result<tasks::Model, CommentError> {
    tasks::Entity::find()
        .filter(tasks::Column::TaskKey.eq(key))
        .filter(tasks::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(CommentError::NotFound)
}

/// @提及分隔符:名字取 @ 后连续的非空白、非常见标点片段,最长 80 字符。
const MENTION_DELIMITERS: &[char] = &[
    '@', ' ', '\t', '\n', '\r', ',', '.', ';', ':', '!', '?', '(', ')', '[', ']', '{', '}', '"', '\'', '，', '。', '、', '；', '：', '！', '？', '（', '）', '【', '】', '「', '」', '《', '》', '-',
];

fn extract_mentions(body: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find('@') {
        let after = &rest[at + '@'.len_utf8()..];
        let name: String = after.chars().take_while(|c| !MENTION_DELIMITERS.contains(c)).take(80).collect();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
        rest = after;
    }
    names
}

/// 项目直接成员 显示名 → 用户 id 映射,@提及按显示名精确匹配。
async fn project_member_names(db: &DatabaseConnection, project_id: Uuid) -> Result<HashMap<String, Uuid>, CommentError> {
    #[derive(Debug, FromQueryResult)]
    struct MemberName {
        display_name: String,
        user_id: Uuid,
    }
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT u.display_name, u.id AS user_id FROM project_members pm JOIN users u ON u.id = pm.user_id WHERE pm.project_id = $1 AND pm.revoked_at IS NULL AND u.is_active = TRUE AND u.deleted_at IS NULL",
        [project_id.into()],
    );
    Ok(MemberName::find_by_statement(statement).all(db).await?.into_iter().map(|row| (row.display_name, row.user_id)).collect())
}
async fn require_read(db: &DatabaseConnection, u: &CurrentUser, p: Uuid) -> Result<(), CommentError> {
    if user_can_read_project(db, u, p).await? { Ok(()) } else { Err(CommentError::Forbidden) }
}
fn required_body(body: String) -> Result<String, CommentError> {
    let value = body.trim();
    if value.is_empty() {
        Err(CommentError::InvalidInput("评论内容不能为空".to_owned()))
    } else if value.chars().count() > 10_000 {
        Err(CommentError::InvalidInput("评论内容不能超过 10000 个字符".to_owned()))
    } else {
        Ok(value.to_owned())
    }
}
