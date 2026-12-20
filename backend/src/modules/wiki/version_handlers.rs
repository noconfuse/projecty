//! Wiki 版本管理 HTTP handlers。

use crate::http::error::{ApiEnvelope, AppError, success};
use crate::http::extractors::CurrentUser;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use uuid::Uuid;

use super::service::{self, WikiError, WikiPerm};
use super::versions;

#[derive(Debug, Deserialize)]
pub struct CreateBookmarkInput {
    pub commit_message: Option<String>,
}

fn map_err(e: WikiError) -> AppError {
    match e {
        WikiError::NotFound => AppError::not_found("文档或版本不存在"),
        WikiError::Forbidden => AppError::forbidden("无访问权限"),
        WikiError::Database(err) => AppError::internal(format!("{err}")),
        WikiError::Crdt(msg) => AppError::internal(format!("CRDT: {msg}")),
        WikiError::InvalidInput(msg) => AppError::bad_request(msg),
        WikiError::VersionConflict { current } => AppError::conflict(format!("文档版本冲突：当前版本为 v{current}")),
        WikiError::GrantNotFound => AppError::not_found("授权不存在"),
    }
}

async fn load_wiki(db: &sea_orm::DatabaseConnection, wiki_id: Uuid) -> Result<projecty_entity::wikis::Model, AppError> {
    projecty_entity::wikis::Entity::find()
        .filter(projecty_entity::wikis::Column::Id.eq(wiki_id))
        .one(db)
        .await
        .map_err(|e| AppError::internal(format!("DB: {e}")))?
        .ok_or_else(|| AppError::not_found("文档不存在"))
}

// 直接在每个 handler 里内联权限检查,不走 block_in_place
async fn check_read_perm(db: &sea_orm::DatabaseConnection, current_user: &CurrentUser, wiki: &projecty_entity::wikis::Model) -> Result<(), AppError> {
    let ok = service::check_user_permission(db, current_user, wiki, WikiPerm::Read).await.map_err(map_err)?;
    if !ok {
        return Err(AppError::forbidden("无访问权限"));
    }
    Ok(())
}

async fn check_write_perm(db: &sea_orm::DatabaseConnection, current_user: &CurrentUser, wiki: &projecty_entity::wikis::Model) -> Result<(), AppError> {
    let ok = service::check_user_permission(db, current_user, wiki, WikiPerm::Write).await.map_err(map_err)?;
    if !ok {
        return Err(AppError::forbidden("无写权限"));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct ListVersionsQuery {
    /// 是否带上每版正文。前端版本历史要用它算「相对上一版改了多少行」。
    /// 默认 false —— 正文按需用 `GET /wikis/{id}/versions/{version_id}/content` 单独读。
    #[serde(default)]
    pub with_content: bool,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

pub async fn list(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(wiki_id): Path<Uuid>,
    Query(query): Query<ListVersionsQuery>,
) -> Result<Json<ApiEnvelope<versions::VersionListResponse>>, AppError> {
    let wiki = load_wiki(&state.db, wiki_id).await?;
    check_read_perm(&state.db, &current_user, &wiki).await?;
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(30);
    let rows = versions::list_versions(&state.db, wiki_id, query.with_content, page, page_size).await.map_err(map_err)?;
    Ok(success(rows))
}

pub async fn create_bookmark(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(wiki_id): Path<Uuid>,
    Json(input): Json<CreateBookmarkInput>,
) -> Result<Json<ApiEnvelope<versions::VersionView>>, AppError> {
    let wiki = load_wiki(&state.db, wiki_id).await?;
    check_write_perm(&state.db, &current_user, &wiki).await?;
    let v = versions::create_bookmark(&state.db, wiki_id, &current_user, input.commit_message).await.map_err(map_err)?;
    Ok(success(v))
}

pub async fn detail(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path((wiki_id, version_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<ApiEnvelope<projecty_entity::wiki_versions::Model>>, AppError> {
    let wiki = load_wiki(&state.db, wiki_id).await?;
    check_read_perm(&state.db, &current_user, &wiki).await?;
    let v = versions::get_version(&state.db, wiki_id, version_id).await.map_err(map_err)?;
    Ok(success(v))
}

pub async fn content(State(state): State<AppState>, current_user: CurrentUser, Path((wiki_id, version_id)): Path<(Uuid, Uuid)>) -> Result<Json<ApiEnvelope<versions::VersionContentView>>, AppError> {
    let wiki = load_wiki(&state.db, wiki_id).await?;
    check_read_perm(&state.db, &current_user, &wiki).await?;
    let v = versions::version_content(&state.db, wiki_id, version_id).await.map_err(map_err)?;
    Ok(success(v))
}

pub async fn restore(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path((wiki_id, version_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<ApiEnvelope<versions::WikiDetailAfterRestore>>, AppError> {
    let wiki = load_wiki(&state.db, wiki_id).await?;
    check_write_perm(&state.db, &current_user, &wiki).await?;
    let v = versions::restore_to_version(&state.db, wiki_id, version_id, &current_user).await.map_err(map_err)?;
    Ok(success(v))
}
