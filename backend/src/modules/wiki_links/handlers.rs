//! 任务-文档关联 HTTP handlers (docs/15 一期)。

use axum::{
    Json,
    extract::{Path, State},
};
use uuid::Uuid;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, TaskKey},
    },
    state::AppState,
};

use super::service::{self, AddWikiLinkRequest, WikiLinkError};

fn map_err(error: WikiLinkError) -> AppError {
    match error {
        WikiLinkError::NotFound => AppError::not_found("任务或文档不存在"),
        WikiLinkError::Forbidden => AppError::access_denied("没有访问权限"),
        WikiLinkError::InvalidInput(message) => AppError::bad_request(message),
        WikiLinkError::Database(error) => {
            tracing::error!(?error, "wiki link database error");
            AppError::internal("数据库错误")
        }
    }
}

pub async fn list_task_links(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<Vec<service::TaskWikiLinkView>>>, AppError> {
    let rows = service::list_task_links(&state.db, &current_user, &task_key).await.map_err(map_err)?;
    Ok(success(rows))
}

pub async fn add_link(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Json(request): Json<AddWikiLinkRequest>,
) -> Result<Json<ApiEnvelope<service::TaskWikiLinkView>>, AppError> {
    let view = service::add_link(&state.db, &current_user, &task_key, request).await.map_err(map_err)?;
    Ok(success(view))
}

pub async fn remove_link(State(state): State<AppState>, current_user: CurrentUser, Path((task_key, wiki_id)): Path<(TaskKey, Uuid)>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    service::remove_link(&state.db, &current_user, &task_key, wiki_id).await.map_err(map_err)?;
    Ok(success(()))
}

pub async fn list_wiki_task_links(State(state): State<AppState>, current_user: CurrentUser, Path(wiki_id): Path<Uuid>) -> Result<Json<ApiEnvelope<Vec<service::WikiTaskLinkView>>>, AppError> {
    let rows = service::list_wiki_task_links(&state.db, &current_user, wiki_id).await.map_err(map_err)?;
    Ok(success(rows))
}
