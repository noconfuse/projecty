use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey},
    },
    modules::stats::service::{self, StatsError},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

fn map_error(e: StatsError) -> AppError {
    match e {
        StatsError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "项目不存在".to_owned(),
        },
        StatsError::Forbidden => AppError::access_denied("没有访问权限"),
        StatsError::EfficiencyManagerOnly => AppError::access_denied("效能数据仅项目负责人可查看"),
        StatsError::Database(e) => {
            tracing::error!(?e, "stats query failed");
            AppError::internal("统计服务暂时不可用")
        }
    }
}

pub async fn overview(State(s): State<AppState>, u: CurrentUser) -> Result<Json<ApiEnvelope<service::Overview>>, AppError> {
    Ok(success(service::overview(&s.db, &u).await.map_err(map_error)?))
}

pub async fn overview_efficiency(State(s): State<AppState>, u: CurrentUser) -> Result<Json<ApiEnvelope<service::OverviewEfficiency>>, AppError> {
    Ok(success(service::overview_efficiency(&s.db, &u).await.map_err(map_error)?))
}

pub async fn project_summary(State(s): State<AppState>, u: CurrentUser, Path(k): Path<ProjectKey>) -> Result<Json<ApiEnvelope<service::ProjectSummary>>, AppError> {
    Ok(success(service::project_summary(&s.db, &u, &k).await.map_err(map_error)?))
}

pub async fn project_efficiency(State(s): State<AppState>, u: CurrentUser, Path(k): Path<ProjectKey>) -> Result<Json<ApiEnvelope<service::ProjectEfficiency>>, AppError> {
    Ok(success(service::project_efficiency(&s.db, &u, &k).await.map_err(map_error)?))
}

pub async fn period_summary(State(s): State<AppState>, u: CurrentUser, Path((k, period_id)): Path<(ProjectKey, Uuid)>) -> Result<Json<ApiEnvelope<service::PeriodSummary>>, AppError> {
    Ok(success(service::period_summary(&s.db, &u, &k, period_id).await.map_err(map_error)?))
}
