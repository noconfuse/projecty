use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey, TaskKey},
    },
    modules::custom_fields::service::{self, CreateFieldRequest, CustomFieldError, UpdateFieldRequest, UpsertValuesRequest},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

fn map_error(e: CustomFieldError) -> AppError {
    match e {
        CustomFieldError::ProjectNotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "项目不存在".to_owned(),
        },
        CustomFieldError::FieldNotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "字段不存在".to_owned(),
        },
        CustomFieldError::TaskNotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "任务不存在".to_owned(),
        },
        CustomFieldError::DuplicateKey => AppError::bad_request("field_key 已存在，请换一个"),
        CustomFieldError::Forbidden => AppError::forbidden("没有权限操作该项目的自定义字段"),
        CustomFieldError::InvalidInput(m) => AppError::bad_request(m),
        CustomFieldError::VersionConflict(m) => AppError {
            status: StatusCode::CONFLICT,
            code: "version_conflict",
            message: m,
        },
        CustomFieldError::Database(e) => {
            tracing::error!(?e, "custom_field db error");
            AppError::internal("自定义字段服务暂时不可用")
        }
    }
}

// —— 字段定义 CRUD ——

pub async fn list_fields(State(s): State<AppState>, u: CurrentUser, Path(project_key): Path<ProjectKey>) -> Result<Json<ApiEnvelope<Vec<service::FieldDefinitionView>>>, AppError> {
    Ok(success(service::list_fields(&s.db, &u, &project_key).await.map_err(map_error)?))
}

pub async fn create_field(
    State(s): State<AppState>,
    u: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Json(r): Json<CreateFieldRequest>,
) -> Result<Json<ApiEnvelope<service::FieldDefinitionView>>, AppError> {
    Ok(success(service::create_field(&s.db, &u, &project_key, r).await.map_err(map_error)?))
}

pub async fn get_field(State(s): State<AppState>, u: CurrentUser, Path((project_key, field_id)): Path<(ProjectKey, Uuid)>) -> Result<Json<ApiEnvelope<service::FieldDefinitionView>>, AppError> {
    Ok(success(service::get_field(&s.db, &u, &project_key, field_id).await.map_err(map_error)?))
}

pub async fn update_field(
    State(s): State<AppState>,
    u: CurrentUser,
    Path((project_key, field_id)): Path<(ProjectKey, Uuid)>,
    Json(r): Json<UpdateFieldRequest>,
) -> Result<Json<ApiEnvelope<service::FieldDefinitionView>>, AppError> {
    Ok(success(service::update_field(&s.db, &u, &project_key, field_id, r).await.map_err(map_error)?))
}

pub async fn delete_field(State(s): State<AppState>, u: CurrentUser, Path((project_key, field_id)): Path<(ProjectKey, Uuid)>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete_field(&s.db, &u, &project_key, field_id).await.map_err(map_error)?;
    Ok(success(serde_json::json!({"message": "字段已删除"})))
}

// —— 任务值 ——

pub async fn list_task_values(State(s): State<AppState>, u: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<Vec<service::TaskFieldValueView>>>, AppError> {
    Ok(success(service::list_task_values(&s.db, &u, &task_key).await.map_err(map_error)?))
}

pub async fn upsert_task_values(
    State(s): State<AppState>,
    u: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Json(r): Json<UpsertValuesRequest>,
) -> Result<Json<ApiEnvelope<Vec<service::TaskFieldValueView>>>, AppError> {
    Ok(success(service::upsert_task_values(&s.db, &u, &task_key, r).await.map_err(map_error)?))
}
