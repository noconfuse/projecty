use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    modules::doc_templates::service::{self, CreateDocTemplateRequest, DocTemplateView, UpdateDocTemplateRequest},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, State},
};
use uuid::Uuid;

fn map_error(e: service::DocTemplateError) -> AppError {
    match e {
        service::DocTemplateError::NotFound => AppError::not_found("模板不存在"),
        service::DocTemplateError::Forbidden => AppError::access_denied("没有权限修改该模板"),
        service::DocTemplateError::InvalidInput(m) => AppError::bad_request(m),
        service::DocTemplateError::DuplicateTitle => AppError::conflict("同名模板已存在"),
        service::DocTemplateError::Database(e) => {
            tracing::error!(?e, "doc template operation failed");
            AppError::internal("模板服务暂时不可用")
        }
    }
}

/// 全部模板。**任何登录用户可调** —— 全局共享，没有项目/部门边界。
pub async fn list(State(s): State<AppState>, u: CurrentUser) -> Result<Json<ApiEnvelope<Vec<DocTemplateView>>>, AppError> {
    Ok(success(service::list(&s.db, &u).await.map_err(map_error)?))
}

pub async fn create(State(s): State<AppState>, u: CurrentUser, Json(r): Json<CreateDocTemplateRequest>) -> Result<Json<ApiEnvelope<DocTemplateView>>, AppError> {
    Ok(success(service::create(&s.db, &u, r).await.map_err(map_error)?))
}

pub async fn update(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, Json(r): Json<UpdateDocTemplateRequest>) -> Result<Json<ApiEnvelope<DocTemplateView>>, AppError> {
    Ok(success(service::update(&s.db, &u, id, r).await.map_err(map_error)?))
}

pub async fn delete(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete(&s.db, &u, id).await.map_err(map_error)?;
    Ok(success(serde_json::json!({ "message": "模板已删除" })))
}
