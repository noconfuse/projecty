use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey},
    },
    modules::project_templates::service::{self, ApplyTemplateRequest, CreateTemplateRequest, SaveFromProjectRequest, TemplateError},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

fn map_error(e: TemplateError) -> AppError {
    match e {
        TemplateError::ProjectNotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "项目不存在".to_owned(),
        },
        TemplateError::TemplateNotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "模板不存在".to_owned(),
        },
        TemplateError::Forbidden => AppError::access_denied("没有操作权限"),
        TemplateError::InvalidInput(m) => AppError::bad_request(m),
        TemplateError::Database(e) => {
            tracing::error!(?e, "template db error");
            AppError::internal("项目模板服务暂时不可用")
        }
    }
}

pub async fn list(State(s): State<AppState>, u: CurrentUser) -> Result<Json<ApiEnvelope<Vec<service::TemplateView>>>, AppError> {
    Ok(success(service::list(&s.db, &u).await.map_err(map_error)?))
}

pub async fn create(State(s): State<AppState>, u: CurrentUser, Json(r): Json<CreateTemplateRequest>) -> Result<Json<ApiEnvelope<service::TemplateView>>, AppError> {
    Ok(success(service::create(&s.db, &u, r).await.map_err(map_error)?))
}

pub async fn get(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<service::TemplateView>>, AppError> {
    Ok(success(service::get(&s.db, &u, id).await.map_err(map_error)?))
}

pub async fn delete(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete(&s.db, &u, id).await.map_err(map_error)?;
    Ok(success(serde_json::json!({"message": "模板已删除"})))
}

pub async fn apply(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, Json(r): Json<ApplyTemplateRequest>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    let outcome = service::apply(&s.db, &u, id, r).await.map_err(map_error)?;
    Ok(success(serde_json::json!({
        "project_key": outcome.project.project_key,
        "message": "项目已从模板创建",
        // 骨架降级区（文档/链）的失败告警；空数组 = 全部成功
        "warnings": outcome.warnings,
    })))
}

pub async fn save_from_project(
    State(s): State<AppState>,
    u: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Json(r): Json<SaveFromProjectRequest>,
) -> Result<Json<ApiEnvelope<service::TemplateView>>, AppError> {
    Ok(success(service::save_from_project(&s.db, &u, &project_key, r).await.map_err(map_error)?))
}
