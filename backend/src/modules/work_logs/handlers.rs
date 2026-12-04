use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey, TaskKey},
    },
    modules::work_logs::service::{self, CreateWorkLogRequest, ListQuery, WorkLogError},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::NaiveDate;
use serde::Deserialize;
use uuid::Uuid;

fn map_error(e: WorkLogError) -> AppError {
    match e {
        WorkLogError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "工时记录或关联对象不存在".to_owned(),
        },
        WorkLogError::Forbidden => AppError::access_denied("没有操作权限"),
        WorkLogError::InvalidInput(m) => AppError::bad_request(m),
        WorkLogError::Database(e) => {
            tracing::error!(?e, "work_log operation failed");
            AppError::internal("工时服务暂时不可用")
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ListQueryParams {
    pub project_id: Option<Uuid>,
    pub project_key: Option<String>,
    pub task_id: Option<Uuid>,
    pub task_key: Option<String>,
    pub user_id: Option<Uuid>,
    pub date_from: Option<NaiveDate>,
    pub date_to: Option<NaiveDate>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

impl From<ListQueryParams> for ListQuery {
    fn from(q: ListQueryParams) -> Self {
        Self {
            project_id: q.project_id,
            project_key: q.project_key.map(|k| ProjectKey::normalize(&k)),
            task_id: q.task_id,
            task_key: q.task_key.map(|k| TaskKey::normalize(&k)),
            user_id: q.user_id,
            date_from: q.date_from,
            date_to: q.date_to,
            page: q.page,
            page_size: q.page_size,
        }
    }
}

pub async fn list(State(s): State<AppState>, u: CurrentUser, Query(q): Query<ListQueryParams>) -> Result<Json<ApiEnvelope<service::WorkLogListResponse>>, AppError> {
    Ok(success(service::list(&s.db, &u, q.into()).await.map_err(map_error)?))
}

pub async fn create(State(s): State<AppState>, u: CurrentUser, Json(mut r): Json<CreateWorkLogRequest>) -> Result<Json<ApiEnvelope<service::WorkLogView>>, AppError> {
    // project_key / task_key 来自请求体（非路径参数），在入口按同一套规则归一化
    r.project_key = r.project_key.map(|k| ProjectKey::normalize(&k));
    r.task_key = r.task_key.map(|k| TaskKey::normalize(&k));
    Ok(success(service::create(&s.db, &u, r).await.map_err(map_error)?))
}

pub async fn list_by_project(
    State(s): State<AppState>,
    u: CurrentUser,
    Path(k): Path<ProjectKey>,
    Query(q): Query<ListQueryParams>,
) -> Result<Json<ApiEnvelope<service::WorkLogListResponse>>, AppError> {
    Ok(success(service::list_by_project(&s.db, &u, &k, q.into()).await.map_err(map_error)?))
}

pub async fn list_by_task(State(s): State<AppState>, u: CurrentUser, Path(k): Path<TaskKey>, Query(q): Query<ListQueryParams>) -> Result<Json<ApiEnvelope<service::WorkLogListResponse>>, AppError> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(30);
    Ok(success(service::list_by_task(&s.db, &u, &k, page, page_size).await.map_err(map_error)?))
}
