//! 任务交接单：**一轮一张新单**，单子是一篇项目文档。
//!
//! 单据正文里固定两个小节（见 `wiki::sections`）：
//! - 「交付内容」—— 交付方填。进「评审中」的判据。
//! - 「评审结果」—— 评审方填。出「评审中」的判据（通过、退回都要）。
//!
//! 为什么一轮一张：整篇覆盖写文档有写残风险，且上一轮的「评审结果」不会自己消失 ——
//! 每轮一张新单从结构上规避这两件事。
//!
//! 门槛（`ensure_can_enter_review` / `ensure_can_leave_review`）供
//! `tasks::service` 的 `transition` 与 `move_task` **两个入口**共用；子任务不走这套。

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use projecty_entity::{doc_templates, task_handovers, tasks, wiki_crdt, wikis};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::Serialize;
use uuid::Uuid;

use crate::application::authz;
use crate::http::extractors::CurrentUser;
use crate::modules::tasks::service::{TaskError, find_task};
use crate::modules::wiki::crdt::{decode_state, markdown_source};
use crate::modules::wiki::sections::{self, HANDOVER_DELIVERY_SECTION, HANDOVER_REVIEW_SECTION};
use crate::modules::wiki::service::{self as wiki_service, CreateWikiInput, WikiError};

/// 内置「交接单」模板 id（见迁移 `m20261011_000074_task_handovers`）。
pub const HANDOVER_TEMPLATE_ID: &str = "11111111-1111-4111-8111-111111111106";

/// 模板行缺失时的兜底正文。
///
/// ⚠️ 两个小节下面**必须是空的** —— 判「填没填」靠的就是小节正文非空，
///    塞任何占位文字（哪怕一个 `-`）都会让门槛形同虚设。
const FALLBACK_SOURCE: &str = "> 交付方填「交付内容」，评审方填「评审结果」；两半都填齐，任务才能流转。\n\n## 交付内容\n\n## 评审结果\n";

#[derive(Debug, thiserror::Error)]
pub enum HandoverError {
    #[error("任务或交接单不存在")]
    NotFound,
    #[error("没有权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

#[derive(Debug, Serialize)]
pub struct HandoverView {
    pub id: Uuid,
    pub round_no: i32,
    pub wiki_id: Uuid,
    /// 单据文档的标题；文档已被删则为空串（前端据此提示）
    pub wiki_title: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    /// NULL = 本轮还没评审；approved = 去了完成列；rejected = 退回
    pub outcome: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    /// 两个半边填没填 —— 服务端算（要解 CRDT），前端别自己解析正文
    pub delivery_filled: bool,
    pub review_filled: bool,
}

fn map_task_err(error: TaskError) -> HandoverError {
    match error {
        TaskError::NotFound => HandoverError::NotFound,
        TaskError::Database(error) => HandoverError::Database(error),
        _ => HandoverError::Forbidden,
    }
}

fn map_wiki_err(error: WikiError) -> HandoverError {
    match error {
        WikiError::Database(error) => HandoverError::Database(error),
        WikiError::InvalidInput(message) => HandoverError::InvalidInput(message),
        WikiError::Forbidden => HandoverError::Forbidden,
        _ => HandoverError::Forbidden,
    }
}

async fn require_project_role(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid, write: bool) -> Result<(), HandoverError> {
    if current_user.system_role.is_super_admin() {
        return Ok(());
    }
    let role = authz::resolve_effective_project_role(db, current_user.user_id, project_id).await?;
    let allowed = if write {
        authz::require_task_write(role).is_ok()
    } else {
        authz::require_project_read(role).is_ok()
    };
    if allowed { Ok(()) } else { Err(HandoverError::Forbidden) }
}

/// 最新一轮交接单（`round_no` 最大）。
async fn latest<C: ConnectionTrait>(conn: &C, task_id: Uuid) -> Result<Option<task_handovers::Model>, HandoverError> {
    Ok(task_handovers::Entity::find()
        .filter(task_handovers::Column::TaskId.eq(task_id))
        .order_by_desc(task_handovers::Column::RoundNo)
        .one(conn)
        .await?)
}

/// 单据正文（从 CRDT 真源解码）。
async fn markdown_of<C: ConnectionTrait>(conn: &C, wiki_id: Uuid) -> Result<String, HandoverError> {
    let Some(row) = wiki_crdt::Entity::find_by_id(wiki_id).one(conn).await? else {
        return Ok(String::new());
    };
    Ok(decode_state(&row.crdt_state).map(|doc| markdown_source(&doc)).unwrap_or_default())
}

fn to_view(row: task_handovers::Model, title: String, markdown: &str) -> HandoverView {
    HandoverView {
        id: row.id,
        round_no: row.round_no,
        wiki_id: row.wiki_id,
        wiki_title: title,
        created_by: row.created_by,
        created_at: row.created_at,
        outcome: row.outcome,
        reviewed_at: row.reviewed_at,
        delivery_filled: sections::is_section_filled(markdown, HANDOVER_DELIVERY_SECTION),
        review_filled: sections::is_section_filled(markdown, HANDOVER_REVIEW_SECTION),
    }
}

/// 任务视角：列出全部轮次（新的在前）。
pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<Vec<HandoverView>, HandoverError> {
    let task = find_task(db, task_key, false).await.map_err(map_task_err)?;
    require_project_role(db, current_user, task.project_id, false).await?;
    let rows = task_handovers::Entity::find()
        .filter(task_handovers::Column::TaskId.eq(task.id))
        .order_by_desc(task_handovers::Column::RoundNo)
        .all(db)
        .await?;
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let wiki_ids: Vec<Uuid> = rows.iter().map(|row| row.wiki_id).collect();
    let titles: HashMap<Uuid, String> = wikis::Entity::find()
        .filter(wikis::Column::Id.is_in(wiki_ids))
        .filter(wikis::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|wiki| (wiki.id, wiki.title))
        .collect();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let markdown = markdown_of(db, row.wiki_id).await?;
        let title = titles.get(&row.wiki_id).cloned().unwrap_or_default();
        out.push(to_view(row, title, &markdown));
    }
    Ok(out)
}

/// 新建**本轮**交接单：用内置模板建一篇项目文档 + 落一行。
///
/// 最新一轮还没评审完时拒绝新建（先走完或删掉它），避免出现两个并行的"当前轮"。
pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<HandoverView, HandoverError> {
    let task = find_task(db, task_key, false).await.map_err(map_task_err)?;
    require_project_role(db, current_user, task.project_id, true).await?;
    if task.parent_task_id.is_some() {
        return Err(HandoverError::InvalidInput("子任务不需要交接单：交付-评审只用于主任务".to_owned()));
    }
    let last = latest(db, task.id).await?;
    if let Some(handover) = &last
        && handover.outcome.is_none()
    {
        return Err(HandoverError::InvalidInput(format!("第 {} 轮交接单还没评审完：先把它走完，或删掉它再新建下一轮。", handover.round_no)));
    }
    let round_no = last.map(|handover| handover.round_no).unwrap_or(0) + 1;

    // 模板正文（模板被删/改坏时退到兜底骨架，保证两个小节一定在）
    let source = match Uuid::parse_str(HANDOVER_TEMPLATE_ID) {
        Ok(id) => doc_templates::Entity::find_by_id(id).one(db).await?.map(|template| template.source),
        Err(_) => None,
    }
    .unwrap_or_else(|| FALLBACK_SOURCE.to_owned());

    let title = format!("{} 交接单 · 第 {} 轮", task.task_key, round_no);
    let doc = wiki_service::create(
        db,
        current_user,
        CreateWikiInput {
            scope: "project".to_owned(),
            scope_id: Some(task.project_id),
            kind: "markdown".to_owned(),
            title,
            source: Some(source.clone()),
            visibility: None,
            folder_id: None,
        },
    )
    .await
    .map_err(map_wiki_err)?;
    let wiki_id = doc.view.id;

    let row = task_handovers::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_id: Set(task.id),
        round_no: Set(round_no),
        wiki_id: Set(wiki_id),
        created_by: Set(current_user.user_id),
        created_at: Set(Utc::now()),
        outcome: Set(None),
        reviewed_at: Set(None),
    }
    .insert(db)
    .await;
    let row = match row {
        Ok(row) => row,
        Err(error) => {
            // 落表失败就别留一篇孤儿文档
            let _ = wiki_service::delete(db, current_user, wiki_id).await;
            return Err(error.into());
        }
    };
    Ok(to_view(row, doc.view.title, &source))
}

/// 删除**最新一轮**交接单（建错了用）。单据文档一并软删，失败不影响删除本身。
pub async fn remove(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, handover_id: Uuid) -> Result<(), HandoverError> {
    let task = find_task(db, task_key, false).await.map_err(map_task_err)?;
    require_project_role(db, current_user, task.project_id, true).await?;
    let row = task_handovers::Entity::find_by_id(handover_id)
        .filter(task_handovers::Column::TaskId.eq(task.id))
        .one(db)
        .await?
        .ok_or(HandoverError::NotFound)?;
    if latest(db, task.id).await?.map(|handover| handover.id) != Some(row.id) {
        return Err(HandoverError::InvalidInput("只能删除最新一轮交接单".to_owned()));
    }
    task_handovers::Entity::delete_by_id(row.id).exec(db).await?;
    if let Err(error) = wiki_service::delete(db, current_user, row.wiki_id).await {
        tracing::warn!(?error, wiki_id = %row.wiki_id, "handover doc delete failed");
    }
    Ok(())
}

// ---------- 流转门槛（供 `tasks::service` 调用） ----------

/// 进「评审中」：必须已有本轮交接单，「交付内容」已填，且该轮尚未评审过。
pub async fn ensure_can_enter_review<C: ConnectionTrait + Send + Sync>(conn: &C, task: &tasks::Model) -> Result<(), HandoverError> {
    let Some(handover) = latest(conn, task.id).await? else {
        return Err(HandoverError::InvalidInput(format!(
            "任务 {} 还没有交接单：请先新建本轮交接单，把「{}」写清楚，再切到「评审中」。",
            task.task_key, HANDOVER_DELIVERY_SECTION
        )));
    };
    if handover.outcome.is_some() {
        return Err(HandoverError::InvalidInput(format!(
            "第 {} 轮交接单已经评审过了：请先新建本轮交接单，再切到「评审中」。",
            handover.round_no
        )));
    }
    let markdown = markdown_of(conn, handover.wiki_id).await?;
    if !sections::is_section_filled(&markdown, HANDOVER_DELIVERY_SECTION) {
        return Err(HandoverError::InvalidInput(format!(
            "第 {} 轮交接单的「{}」还是空的：把本次交付的内容写进去，再切到「评审中」。",
            handover.round_no, HANDOVER_DELIVERY_SECTION
        )));
    }
    Ok(())
}

/// 出「评审中」：本轮交接单的「评审结果」必须已填（通过、退回都要）。
pub async fn ensure_can_leave_review<C: ConnectionTrait + Send + Sync>(conn: &C, task: &tasks::Model) -> Result<(), HandoverError> {
    let Some(handover) = latest(conn, task.id).await? else {
        return Err(HandoverError::InvalidInput(format!(
            "任务 {} 没有交接单：请先新建本轮交接单，在「{}」写下评审结论，再离开「评审中」。",
            task.task_key, HANDOVER_REVIEW_SECTION
        )));
    };
    let markdown = markdown_of(conn, handover.wiki_id).await?;
    if !sections::is_section_filled(&markdown, HANDOVER_REVIEW_SECTION) {
        return Err(HandoverError::InvalidInput(format!(
            "第 {} 轮交接单的「{}」还是空的：先把评审结论写进去，再离开「评审中」。",
            handover.round_no, HANDOVER_REVIEW_SECTION
        )));
    }
    Ok(())
}

/// 出「评审中」后把结论写回本轮交接单（`approved` = 去了完成列）。
pub async fn mark_reviewed<C: ConnectionTrait + Send + Sync>(conn: &C, task_id: Uuid, approved: bool) -> Result<(), HandoverError> {
    let Some(handover) = latest(conn, task_id).await? else {
        return Ok(());
    };
    let mut active: task_handovers::ActiveModel = handover.into();
    active.outcome = Set(Some(if approved { "approved" } else { "rejected" }.to_owned()));
    active.reviewed_at = Set(Some(Utc::now()));
    active.update(conn).await?;
    Ok(())
}
