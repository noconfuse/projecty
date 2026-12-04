//! Wiki HTTP handlers:列表/创建/详情/更新/软删除。

use crate::http::error::{ApiEnvelope, AppError, success};
use crate::http::extractors::{CurrentUser, TaskKey};
use crate::modules::attachments::handlers::percent_encoding;
use crate::state::AppState;
use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::header,
    response::Response,
};
use serde::Deserialize;
use uuid::Uuid;

use super::manual;
use super::service::{self, AddGrantInput, CreateWikiInput, UpdateWikiInput, WikiError};

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub scope: Option<String>,
    pub scope_id: Option<Uuid>,
}

pub async fn list(State(state): State<AppState>, current_user: CurrentUser, Query(q): Query<ListQuery>) -> Result<Json<ApiEnvelope<Vec<service::WikiView>>>, AppError> {
    let scope = q.scope.unwrap_or_else(|| "project".to_owned());
    let rows = service::list(&state.db, &current_user, &scope, q.scope_id).await.map_err(map_err)?;
    Ok(success(rows))
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub keyword: String,
    pub scope_id: Option<Uuid>,
}

pub async fn search(State(state): State<AppState>, current_user: CurrentUser, Query(q): Query<SearchQuery>) -> Result<Json<ApiEnvelope<Vec<service::WikiSearchHit>>>, AppError> {
    let hits = service::search(&state.db, &current_user, &q.keyword, q.scope_id).await.map_err(map_err)?;
    Ok(success(hits))
}

/// 首页聚合(知识库首页):九个分组一次取回,权限口径与 search 一致。
pub async fn home(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<service::HomePayload>>, AppError> {
    let payload = service::home(&state.db, &current_user).await.map_err(map_err)?;
    Ok(success(payload))
}

pub async fn create(State(state): State<AppState>, current_user: CurrentUser, Json(input): Json<CreateWikiInput>) -> Result<Json<ApiEnvelope<service::WikiDetailView>>, AppError> {
    let view = service::create(&state.db, &current_user, input).await.map_err(map_err)?;
    Ok(success(view))
}

pub async fn detail(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<service::WikiDetailView>>, AppError> {
    let view = service::get(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    Ok(success(view))
}

pub async fn update(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>, Json(input): Json<UpdateWikiInput>) -> Result<Json<ApiEnvelope<service::WikiView>>, AppError> {
    // 可见性切换与**移动目录**都属于权限变更(目录授权会被文档继承),需重校验在线协作者
    // (公开→私有会踢出失去权限的人;移出被授权目录同理)
    let need_recheck = input.visibility.is_some() || input.folder_id.is_some();
    let view = service::update(&state.db, &current_user, wiki_id, input).await.map_err(map_err)?;
    if need_recheck {
        state.wiki_registry.recheck_doc(&state.db, wiki_id).await;
    }
    Ok(success(view))
}

pub async fn delete(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    service::delete(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    Ok(success(()))
}

pub async fn read_content(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<service::WikiContentView>>, AppError> {
    let view = service::read_content(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    Ok(success(view))
}

/// 导出 Markdown 源文本(text/markdown 附件下载,文件名走 RFC 5987)。
pub async fn export(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Response, AppError> {
    let (title, source) = service::export_markdown(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    let encoded = percent_encoding(format!("{title}.md").as_bytes());
    Response::builder()
        .header(header::CONTENT_TYPE, "text/markdown; charset=utf-8")
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"document.md\"; filename*=UTF-8''{encoded}"))
        .body(Body::from(source))
        .map_err(|_| AppError::internal("导出暂时不可用"))
}

#[derive(Debug, Deserialize)]
pub struct UpdateContentInput {
    pub source: String,
    /// 乐观锁:声明基于哪个版本写入,版本不匹配返回 409
    pub base_version: Option<i32>,
}

pub async fn update_content(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(wiki_id): Path<Uuid>,
    Json(input): Json<UpdateContentInput>,
) -> Result<Json<ApiEnvelope<service::WikiDetailView>>, AppError> {
    let view = service::update_content(&state.db, &current_user, wiki_id, input.source, input.base_version).await.map_err(map_err)?;
    Ok(success(view))
}

// ---------- 文档级授权 ----------

pub async fn list_grants(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<Vec<service::WikiGrantView>>>, AppError> {
    let rows = service::list_grants(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    Ok(success(rows))
}

pub async fn add_grant(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(wiki_id): Path<Uuid>,
    Json(input): Json<AddGrantInput>,
) -> Result<Json<ApiEnvelope<service::WikiGrantView>>, AppError> {
    let view = service::add_grant(&state.db, &current_user, wiki_id, input).await.map_err(map_err)?;
    // 授权变更热生效:重校验在线协作者(升级/降级/踢出)
    state.wiki_registry.recheck_doc(&state.db, wiki_id).await;
    Ok(success(view))
}

pub async fn revoke_grant(State(state): State<AppState>, current_user: CurrentUser, Path((wiki_id, grant_id)): Path<(Uuid, Uuid)>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    service::revoke_grant(&state.db, &current_user, wiki_id, grant_id).await.map_err(map_err)?;
    state.wiki_registry.recheck_doc(&state.db, wiki_id).await;
    Ok(success(()))
}

/// 公开读手册：**不要求登录**。
///
/// 给「把手册发给还没有账号的人」用（产品文档、只读、无用户数据）。
/// 除内置手册外一篇都读不到，判据与理由见 `manual::public_pages`。
///
/// ⚠️ 这里**故意**不加 `CurrentUser`。别为了「统一」把它加上 —— 那等于把公开入口关掉。
pub async fn public_manual(State(state): State<AppState>) -> Result<Json<ApiEnvelope<Vec<manual::PublicPage>>>, AppError> {
    let pages = manual::public_pages(&state.db).await.map_err(|e| {
        tracing::error!(?e, "public manual query failed");
        AppError::internal("手册读取暂时不可用")
    })?;
    Ok(success(pages))
}

/// 公开读**普通文档**：**不要求登录**。
///
/// 只认 `visibility = 'internet'`（创建者在「文档权限」里手动开的「公网公开」那一档）。
/// 关掉这一档之后旧链接**立刻** 404 —— 没有缓存，每次请求都现查。
///
/// 这是与 `public_manual` 并列的第二个公开出口，全仓只有这两个 handler 不挂 `CurrentUser`。
/// ⚠️ 同样**故意**不加 `CurrentUser`。加了就等于把「公网公开」这个功能整个关掉。
///
/// 返回体只含**标题与正文**（`manual::PublicPage`）：`created_by` / `scope` /
/// `scope_id` / `folder_id` 这类内部字段一律不下发。
pub async fn public_doc(State(state): State<AppState>, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<manual::PublicPage>>, AppError> {
    let page = manual::public_doc(&state.db, wiki_id).await.map_err(|e| {
        tracing::error!(?e, "public doc query failed");
        AppError::internal("文档读取暂时不可用")
    })?;
    // 不存在 / 没开公网 / 已删除 —— **一律 404，不区分**：区分开等于告诉未登录的人
    // 「这个 id 是存在的，只是没公开」。
    page.map(success).ok_or_else(|| AppError::not_found("文档不存在或未公开"))
}

pub async fn list_backlinks(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<Vec<service::BacklinkView>>>, AppError> {
    let rows = service::list_backlinks(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    Ok(success(rows))
}

/// 「哪些文档的正文里提到了这个任务」——任务页的「正文提到」区块（docs/15 §9.4）。
pub async fn list_task_mentions(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<Vec<service::DocMentionView>>>, AppError> {
    let rows = service::list_task_mentions(&state.db, &current_user, &task_key).await.map_err(map_err)?;
    Ok(success(rows))
}

pub(crate) fn map_err(e: WikiError) -> AppError {
    match e {
        WikiError::NotFound => AppError::not_found("文档不存在"),
        WikiError::GrantNotFound => AppError::not_found("授权不存在"),
        WikiError::Forbidden => AppError::access_denied("没有访问权限"),
        WikiError::InvalidInput(msg) => AppError::bad_request(msg),
        WikiError::VersionConflict { current } => AppError::conflict(format!("文档版本冲突：当前版本为 v{current}，请重新读取最新内容后重试")),
        WikiError::Database(err) => {
            tracing::error!(?err, "wiki database error");
            AppError::internal("数据库错误".to_string())
        }
        WikiError::Crdt(msg) => {
            tracing::error!(msg, "wiki crdt error");
            AppError::internal(format!("CRDT 错误: {msg}"))
        }
    }
}
