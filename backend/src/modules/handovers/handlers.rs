//! 任务交接单 HTTP handlers。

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

use super::service::{self, HandoverError, HandoverView};

fn map_err(error: HandoverError) -> AppError {
    match error {
        HandoverError::NotFound => AppError::not_found("任务或交接单不存在"),
        HandoverError::Forbidden => AppError::access_denied("没有权限"),
        HandoverError::InvalidInput(message) => AppError::bad_request(message),
        HandoverError::Database(error) => {
            tracing::error!(?error, "handover database error");
            AppError::internal("数据库错误")
        }
    }
}

pub async fn list(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<Vec<HandoverView>>>, AppError> {
    let rows = service::list(&state.db, &current_user, &task_key).await.map_err(map_err)?;
    Ok(success(rows))
}

pub async fn create(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<HandoverView>>, AppError> {
    let view = service::create(&state.db, &current_user, &task_key).await.map_err(map_err)?;
    Ok(success(view))
}

pub async fn remove(State(state): State<AppState>, current_user: CurrentUser, Path((task_key, handover_id)): Path<(TaskKey, Uuid)>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    service::remove(&state.db, &current_user, &task_key, handover_id).await.map_err(map_err)?;
    Ok(success(()))
}
