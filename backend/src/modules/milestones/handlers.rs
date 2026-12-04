use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey},
    },
    modules::milestones::service::{
        self, CreateMilestoneRequest, CreateStatusRequest, DeleteMilestoneRequest, MilestoneListResponse, MilestoneView, StatusOrderRequest, UpdateMilestoneRequest, UpdateStatusRequest,
    },
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::Deserialize;
use uuid::Uuid;

/// 里程碑列表分页参数。
#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}
fn map_error(error: service::MilestoneError) -> AppError {
    match error {
        service::MilestoneError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "项目或里程碑不存在".to_owned(),
        },
        service::MilestoneError::Forbidden => AppError::access_denied("没有项目管理权限"),
        service::MilestoneError::InvalidInput(m) => AppError::bad_request(m),
        service::MilestoneError::VersionConflict(m) => AppError {
            status: StatusCode::CONFLICT,
            code: "version_conflict",
            message: m,
        },
        service::MilestoneError::Database(e) => {
            tracing::error!(?e, "milestone operation failed");
            AppError::internal("里程碑服务暂时不可用")
        }
        service::MilestoneError::Serialization(e) => {
            tracing::error!(?e, "milestone audit serialization failed");
            AppError::internal("里程碑操作记录暂时不可用")
        }
    }
}
pub async fn statuses(State(s): State<AppState>, u: CurrentUser, Path(k): Path<ProjectKey>) -> Result<Json<ApiEnvelope<Vec<service::ProjectStatusView>>>, AppError> {
    Ok(success(service::list_statuses(&s.db, &u, &k).await.map_err(map_error)?))
}
pub async fn reorder_statuses(
    State(s): State<AppState>,
    u: CurrentUser,
    Path(k): Path<ProjectKey>,
    Json(r): Json<StatusOrderRequest>,
) -> Result<Json<ApiEnvelope<Vec<service::ProjectStatusView>>>, AppError> {
    Ok(success(service::reorder_statuses(&s.db, &u, &k, r).await.map_err(map_error)?))
}
pub async fn create_status(
    State(s): State<AppState>,
    u: CurrentUser,
    Path(k): Path<ProjectKey>,
    Json(r): Json<CreateStatusRequest>,
) -> Result<Json<ApiEnvelope<service::ProjectStatusView>>, AppError> {
    Ok(success(service::create_status(&s.db, &u, &k, r).await.map_err(map_error)?))
}
pub async fn update_status(
    State(s): State<AppState>,
    u: CurrentUser,
    Path((k, id)): Path<(ProjectKey, Uuid)>,
    Json(r): Json<UpdateStatusRequest>,
) -> Result<Json<ApiEnvelope<service::ProjectStatusView>>, AppError> {
    Ok(success(service::update_status(&s.db, &u, &k, id, r).await.map_err(map_error)?))
}
pub async fn delete_status(State(s): State<AppState>, u: CurrentUser, Path((k, id)): Path<(ProjectKey, Uuid)>) -> Result<Json<ApiEnvelope<Vec<service::ProjectStatusView>>>, AppError> {
    Ok(success(service::delete_status(&s.db, &u, &k, id).await.map_err(map_error)?))
}
pub async fn list(State(s): State<AppState>, u: CurrentUser, Path(k): Path<ProjectKey>, Query(q): Query<ListQuery>) -> Result<Json<ApiEnvelope<MilestoneListResponse>>, AppError> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(30);
    Ok(success(service::list(&s.db, &u, &k, page, page_size).await.map_err(map_error)?))
}
pub async fn create(State(s): State<AppState>, u: CurrentUser, Path(k): Path<ProjectKey>, Json(r): Json<CreateMilestoneRequest>) -> Result<Json<ApiEnvelope<MilestoneView>>, AppError> {
    Ok(success(service::create(&s.db, &u, &k, r).await.map_err(map_error)?))
}
pub async fn update(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, Json(r): Json<UpdateMilestoneRequest>) -> Result<Json<ApiEnvelope<MilestoneView>>, AppError> {
    Ok(success(service::update(&s.db, &u, id, r).await.map_err(map_error)?))
}
pub async fn delete(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, request: Option<Json<DeleteMilestoneRequest>>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete(&s.db, &u, id, request.map(|Json(v)| v).unwrap_or(DeleteMilestoneRequest { reason: None }))
        .await
        .map_err(map_error)?;
    Ok(success(serde_json::json!({"message":"里程碑已逻辑删除"})))
}
