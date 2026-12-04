//! 行内批注（标注浮层）：查阅者选中文本 → 标注，浮层查看/解决。
//!
//! 产品意图：文档的「讨论」不靠改正文，而是挂在被选中的文本上。权限——
//! 能读文档就能标注（读权限）；解决/删除限**作者本人**或**文档写权限**（与「能改正文」对齐）。
//!
//! 锚点 = ProseMirror 文档 position (from_pos, to_pos) + 选中文本冗余 anchor_text。
//! position 在编辑后会漂移，前端渲染时先按 position 取文本比对，不匹配再按
//! anchor_text 搜索回退（MVP 不做 CRDT 级漂移跟踪）。
//!
//! 通知（精确方案）：创建批注 ⇒ 把 anchor_text 定位成**行区间**，通知这些行的**作者**
//! （`blame` 归因：「最后动过这行的人」即该行现在的负责人；兜底 = 文档创建者）；
//! 批注被解决 ⇒ 站内回告批注作者。恢复 / 删除不通知（安静优先）。

use axum::{
    Json,
    extract::{Path, State},
};
use chrono::{DateTime, Utc};
use projecty_entity::{users, wiki_annotations, wiki_crdt, wikis};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::http::{
    error::{ApiEnvelope, AppError, success},
    extractors::CurrentUser,
};
use crate::state::AppState;

use super::crdt::{decode_state, markdown_source};
use super::handlers::map_err;
use super::service::{WikiError, WikiPerm, check_user_permission};
use super::{blame, collab};

#[derive(Debug, Serialize)]
pub struct AnnotationView {
    pub id: Uuid,
    pub wiki_id: Uuid,
    pub from_pos: i32,
    pub to_pos: i32,
    pub anchor_text: String,
    pub body: String,
    pub author_id: Uuid,
    pub author_name: Option<String>,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAnnotationRequest {
    pub from_pos: i32,
    pub to_pos: i32,
    pub anchor_text: String,
    pub body: String,
}

async fn find_wiki(db: &DatabaseConnection, wiki_id: Uuid) -> Result<wikis::Model, WikiError> {
    wikis::Entity::find_by_id(wiki_id).filter(wikis::Column::DeletedAt.is_null()).one(db).await?.ok_or(WikiError::NotFound)
}

async fn to_view(db: &DatabaseConnection, row: wiki_annotations::Model) -> Result<AnnotationView, WikiError> {
    let author_name = users::Entity::find_by_id(row.author_id).one(db).await?.map(|u| u.display_name);
    Ok(AnnotationView {
        id: row.id,
        wiki_id: row.wiki_id,
        from_pos: row.from_pos,
        to_pos: row.to_pos,
        anchor_text: row.anchor_text,
        body: row.body,
        author_id: row.author_id,
        author_name,
        created_at: row.created_at,
        resolved_at: row.resolved_at,
    })
}

/// 能读文档就能标注（查阅者讨论，不需要能改正文）。
async fn require_read(db: &DatabaseConnection, u: &CurrentUser, wiki_id: Uuid) -> Result<wikis::Model, WikiError> {
    let wiki = find_wiki(db, wiki_id).await?;
    if !check_user_permission(db, u, &wiki, WikiPerm::Read).await? {
        return Err(WikiError::Forbidden);
    }
    Ok(wiki)
}

// ---------- 通知：「这一行的作者」 ----------

/// 批注接收人数量上限：选区异常跨大段（比如全选）时不炸半个公司 —— 安静优先。
const MAX_ANNOTATION_RECIPIENTS: usize = 8;

/// 任意空白串 → 单个空格。`anchor_text` 是 PM `textBetween` 的产物（块边界就是一个
/// 空格），而 markdown 里块边界是**换行**；两侧不归一到同一口径，跨段选区永远匹配不上。
fn squash_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 把 `anchor_text` 在当前 markdown 里定位成**行区间**（0 起、含端点）。
/// 两侧都按「空白串 → 单空格」归一后做子串匹配；命中段首末字符所在的行即所求
/// （needle 经 trim + squash，首末必为内容字符，端点行号不受折行空格影响）。
/// 找不到（正文已改得面目全非）⇒ None，调用方走兜底。
fn locate_lines(text: &str, anchor: &str) -> Option<(usize, usize)> {
    let needle: Vec<char> = squash_ws(anchor).chars().collect();
    if needle.is_empty() {
        return None;
    }
    // 归一化正文，并给每个归一化字符记下它在原文的第几行。
    // 行号口径与 `blame` 一致：数 '\n'（先归一 CRLF/CR；末尾换行不产生内容字符，天然不算行）。
    let mut hay: Vec<char> = Vec::with_capacity(text.len());
    let mut line_of: Vec<usize> = Vec::with_capacity(text.len());
    let mut line = 0usize;
    let mut pending_ws = false;
    for ch in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
        if ch == '\n' {
            line += 1;
            pending_ws = true;
            continue;
        }
        if ch.is_whitespace() {
            pending_ws = true;
            continue;
        }
        if pending_ws && !hay.is_empty() {
            hay.push(' ');
            line_of.push(line);
        }
        pending_ws = false;
        hay.push(ch);
        line_of.push(line);
    }
    let start = hay.windows(needle.len()).position(|w| w == needle.as_slice())?;
    Some((line_of[start], line_of[start + needle.len() - 1]))
}

/// 取「当前正文 + 逐行作者」快照：协作会话在线时用内存里那份（最新，批注往往就发生在
/// 文档正开着协作的时候）；不在会话里就从 `wiki_crdt` 恢复（`Tracker::from_stored`
/// 自带指纹校验，对不上整份降级「未标注」—— 宁可兜底通知文档创建者，也不能张冠李戴）。
async fn blame_snapshot(state: &AppState, wiki_id: Uuid) -> Option<(String, blame::Tracker)> {
    if let Some(entry) = state.wiki_registry.docs.get(&wiki_id) {
        let text = markdown_source(&entry.doc);
        let tracker = collab::lock_blame(&entry.blame).clone();
        return Some((text, tracker));
    }
    let row = wiki_crdt::Entity::find().filter(wiki_crdt::Column::WikiId.eq(wiki_id)).one(&state.db).await.ok()??;
    let doc = decode_state(&row.crdt_state).ok()?;
    let text = markdown_source(&doc);
    let tracker = blame::Tracker::from_stored(row.line_authors.as_ref(), &text);
    Some((text, tracker))
}

/// 批注的接收人 = 被批注**行**的作者（去重、排除批注人）。
/// 行未标注 / 锚点找不到 / 快照取不到 ⇒ 兜底给**文档创建者**；
/// 创建者就是批注人自己时落空（不通知）。
async fn annotation_recipients(state: &AppState, wiki: &wikis::Model, anchor: &str, actor_id: Uuid) -> Vec<Uuid> {
    let mut out: Vec<Uuid> = blame_snapshot(state, wiki.id)
        .await
        .and_then(|(text, tracker)| locate_lines(&text, anchor).map(|(from, to)| tracker.author_ids_in_lines(from, to)))
        .unwrap_or_default();
    if out.is_empty() {
        out.push(wiki.created_by);
    }
    out.retain(|u| *u != actor_id);
    out.truncate(MAX_ANNOTATION_RECIPIENTS);
    out
}

async fn display_name_of(db: &DatabaseConnection, user_id: Uuid) -> String {
    users::Entity::find_by_id(user_id)
        .one(db)
        .await
        .ok()
        .flatten()
        .map(|u| u.display_name)
        .unwrap_or_else(|| "某人".to_owned())
}

// ---------- Handlers ----------

pub async fn list(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<Vec<AnnotationView>>>, AppError> {
    require_read(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    let rows = wiki_annotations::Entity::find()
        .filter(wiki_annotations::Column::WikiId.eq(wiki_id))
        .filter(wiki_annotations::Column::DeletedAt.is_null())
        .order_by_asc(wiki_annotations::Column::CreatedAt)
        .all(&state.db)
        .await
        .map_err(|e| map_err(WikiError::Database(e)))?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(to_view(&state.db, row).await.map_err(map_err)?);
    }
    Ok(success(out))
}

pub async fn create(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(wiki_id): Path<Uuid>,
    Json(req): Json<CreateAnnotationRequest>,
) -> Result<Json<ApiEnvelope<AnnotationView>>, AppError> {
    let wiki = require_read(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    if req.from_pos < 0 || req.to_pos < req.from_pos {
        return Err(map_err(WikiError::InvalidInput("批注区间非法".into())));
    }
    let body = req.body.trim().to_owned();
    let anchor = req.anchor_text.trim().to_owned();
    if body.is_empty() {
        return Err(map_err(WikiError::InvalidInput("批注内容不能为空".into())));
    }
    if anchor.is_empty() {
        return Err(map_err(WikiError::InvalidInput("批注范围不能为空".into())));
    }
    let now = Utc::now();
    let model = wiki_annotations::ActiveModel {
        id: Set(Uuid::now_v7()),
        wiki_id: Set(wiki_id),
        from_pos: Set(req.from_pos),
        to_pos: Set(req.to_pos),
        anchor_text: Set(anchor),
        body: Set(body),
        author_id: Set(current_user.user_id),
        created_at: Set(now),
        updated_at: Set(now),
        resolved_at: Set(None),
        deleted_at: Set(None),
    }
    .insert(&state.db)
    .await
    .map_err(|e| map_err(WikiError::Database(e)))?;
    let view = to_view(&state.db, model).await.map_err(map_err)?;
    // 通知「这一行的作者」：批注挂在谁写的行上，就叫谁来看（站内 + 邮件 + agent 事件流）。
    // ⚠️ 静默失败：通知写不进去不能拖垮一次**已经成功**的批注（与文档变更/提及同一口径）。
    let recipients = annotation_recipients(&state, &wiki, &view.anchor_text, current_user.user_id).await;
    if !recipients.is_empty() {
        let actor_name = display_name_of(&state.db, current_user.user_id).await;
        let quote: String = view.anchor_text.chars().take(40).collect();
        // summary 里带上批注正文（截断）：agent 通道的 prompt 直接拿 summary 开工
        // （详情可用 wiki_list_annotations 自取）；站内通知/邮件也不用点进文档就能看到批注内容。
        let body_quote: String = view.body.chars().take(200).collect();
        let summary = format!("{actor_name} 批注了文档《{}》里你写的行：{}\n批注内容：{}", wiki.title, quote, body_quote);
        let _ = crate::modules::notifications::service::notify_doc_annotated(&state.db, &recipients, current_user.user_id, &actor_name, wiki.id, summary).await;
    }
    Ok(success(view))
}

/// 解决 / 恢复批注（`resolved=true` 解决）。作者本人或文档写权限可操作。
pub async fn set_resolved(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(annotation_id): Path<Uuid>,
    Json(req): Json<SetResolvedRequest>,
) -> Result<Json<ApiEnvelope<AnnotationView>>, AppError> {
    let row = wiki_annotations::Entity::find_by_id(annotation_id)
        .filter(wiki_annotations::Column::DeletedAt.is_null())
        .one(&state.db)
        .await
        .map_err(|e| map_err(WikiError::Database(e)))?
        .ok_or_else(|| map_err(WikiError::NotFound))?;
    let wiki = require_read(&state.db, &current_user, row.wiki_id).await.map_err(map_err)?;
    let can_write = check_user_permission(&state.db, &current_user, &wiki, WikiPerm::Write).await.map_err(map_err)?;
    if row.author_id != current_user.user_id && !can_write {
        return Err(map_err(WikiError::Forbidden));
    }
    let author_id = row.author_id;
    let mut active: wiki_annotations::ActiveModel = row.into();
    active.resolved_at = Set(if req.resolved { Some(Utc::now()) } else { None });
    active.updated_at = Set(Utc::now());
    let saved = active.update(&state.db).await.map_err(|e| map_err(WikiError::Database(e)))?;
    let view = to_view(&state.db, saved).await.map_err(map_err)?;
    // 解决回告：别人解决了你的批注，站内叫一声（不发邮件）。恢复（resolved=false）不叫。
    // ⚠️ 静默失败，理由同 create。
    if req.resolved && author_id != current_user.user_id {
        let actor_name = display_name_of(&state.db, current_user.user_id).await;
        let summary = format!("{actor_name} 解决了你在文档《{}》上的批注", wiki.title);
        let _ = crate::modules::notifications::service::notify_annotation_resolved(&state.db, author_id, current_user.user_id, &actor_name, wiki.id, summary).await;
    }
    Ok(success(view))
}

/// 删除批注（软删）。作者本人或文档写权限可操作。
pub async fn delete(State(state): State<AppState>, current_user: CurrentUser, Path(annotation_id): Path<Uuid>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    let row = wiki_annotations::Entity::find_by_id(annotation_id)
        .filter(wiki_annotations::Column::DeletedAt.is_null())
        .one(&state.db)
        .await
        .map_err(|e| map_err(WikiError::Database(e)))?
        .ok_or_else(|| map_err(WikiError::NotFound))?;
    let wiki = require_read(&state.db, &current_user, row.wiki_id).await.map_err(map_err)?;
    let can_write = check_user_permission(&state.db, &current_user, &wiki, WikiPerm::Write).await.map_err(map_err)?;
    if row.author_id != current_user.user_id && !can_write {
        return Err(map_err(WikiError::Forbidden));
    }
    let mut active: wiki_annotations::ActiveModel = row.into();
    active.deleted_at = Set(Some(Utc::now()));
    active.updated_at = Set(Utc::now());
    active.update(&state.db).await.map_err(|e| map_err(WikiError::Database(e)))?;
    Ok(success(()))
}

#[derive(Debug, Deserialize)]
pub struct SetResolvedRequest {
    pub resolved: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_lines_hits_single_line() {
        let text = "# 标题\n\n第一段正文\n第二段正文";
        assert_eq!(locate_lines(text, "第一段"), Some((2, 2)));
        assert_eq!(locate_lines(text, "第二段正文"), Some((3, 3)));
    }

    #[test]
    fn locate_lines_spans_blocks_like_pm_text_between() {
        // PM textBetween 把块边界变成一个空格；markdown 里是换行（可能多个）。
        let text = "第一段\n\n第二段";
        assert_eq!(locate_lines(text, "第一段 第二段"), Some((0, 2)), "跨段选区要盖住中间的行");
    }

    #[test]
    fn locate_lines_tolerates_whitespace_drift() {
        let text = "行内  有多个   空格\n下一行";
        // 锚点里的空白串和正文不一致也能中（双侧归一）
        assert_eq!(locate_lines(text, "行内 有多个 空格 下一行"), Some((0, 1)));
        // CRLF 归一
        assert_eq!(locate_lines("a\r\nb", "a b"), Some((0, 1)));
    }

    #[test]
    fn locate_lines_returns_none_when_anchor_gone() {
        assert_eq!(locate_lines("完全无关的正文", "被删掉的旧文本"), None);
        assert_eq!(locate_lines("", "任何锚点"), None);
        assert_eq!(locate_lines("有正文", "   "), None, "纯空白锚点不该命中");
    }
}
