use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey},
    },
    modules::periods::service::{self, CreatePeriodRequest, DeferTasksResponse, DeletePeriodRequest, PeriodListResponse, PeriodView, UpdatePeriodRequest},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::Deserialize;
use uuid::Uuid;

/// 周期列表分页参数。
#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}
fn map_error(error: service::PeriodError) -> AppError {
    match error {
        service::PeriodError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "项目或周期不存在".to_owned(),
        },
        service::PeriodError::Forbidden => AppError::access_denied("没有项目管理权限"),
        service::PeriodError::InvalidInput(m) => AppError::bad_request(m),
        service::PeriodError::Database(e) => {
            tracing::error!(?e, "period operation failed");
            AppError::internal("周期服务暂时不可用")
        }
        service::PeriodError::Serialization(e) => {
            tracing::error!(?e, "period audit serialization failed");
            AppError::internal("周期操作记录暂时不可用")
        }
    }
}
pub async fn list(State(s): State<AppState>, u: CurrentUser, Path(k): Path<ProjectKey>, Query(q): Query<ListQuery>) -> Result<Json<ApiEnvelope<PeriodListResponse>>, AppError> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(30);
    Ok(success(service::list(&s.db, &u, &k, page, page_size).await.map_err(map_error)?))
}
pub async fn create(State(s): State<AppState>, u: CurrentUser, Path(k): Path<ProjectKey>, Json(r): Json<CreatePeriodRequest>) -> Result<Json<ApiEnvelope<PeriodView>>, AppError> {
    Ok(success(service::create(&s.db, &u, &k, r).await.map_err(map_error)?))
}
pub async fn update(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, Json(r): Json<UpdatePeriodRequest>) -> Result<Json<ApiEnvelope<PeriodView>>, AppError> {
    Ok(success(service::update(&s.db, &u, id, r).await.map_err(map_error)?))
}
pub async fn start(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<PeriodView>>, AppError> {
    Ok(success(service::start(&s.db, &u, id).await.map_err(map_error)?))
}
pub async fn close(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<PeriodView>>, AppError> {
    Ok(success(service::close(&s.db, &u, id).await.map_err(map_error)?))
}
pub async fn defer_tasks(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<DeferTasksResponse>>, AppError> {
    Ok(success(service::defer_tasks(&s.db, &u, id).await.map_err(map_error)?))
}
pub async fn delete(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, request: Option<Json<DeletePeriodRequest>>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete(&s.db, &u, id, request.map(|Json(v)| v).unwrap_or(DeletePeriodRequest { reason: None }))
        .await
        .map_err(map_error)?;
    Ok(success(serde_json::json!({"message":"周期已删除"})))
}
