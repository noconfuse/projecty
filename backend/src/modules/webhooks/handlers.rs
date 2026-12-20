use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    modules::webhooks::service::{self, CreateSubscriptionRequest, UpdateSubscriptionRequest, WebhookError},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

fn map_error(e: WebhookError) -> AppError {
    match e {
        WebhookError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "Webhook 订阅不存在".to_owned(),
        },
        WebhookError::Forbidden => AppError::access_denied("没有操作权限"),
        WebhookError::InvalidInput(m) => AppError::bad_request(m),
        WebhookError::Database(e) => {
            tracing::error!(?e, "webhook operation failed");
            AppError::internal("Webhook 服务暂时不可用")
        }
    }
}

pub async fn create(State(s): State<AppState>, u: CurrentUser, Json(r): Json<CreateSubscriptionRequest>) -> Result<Json<ApiEnvelope<service::SubscriptionView>>, AppError> {
    Ok(success(service::create(&s.db, &u, r).await.map_err(map_error)?))
}

pub async fn list(State(s): State<AppState>, u: CurrentUser) -> Result<Json<ApiEnvelope<Vec<service::SubscriptionView>>>, AppError> {
    Ok(success(service::list(&s.db, &u).await.map_err(map_error)?))
}

pub async fn get(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<service::SubscriptionView>>, AppError> {
    Ok(success(service::get(&s.db, &u, id).await.map_err(map_error)?))
}

pub async fn delete(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete(&s.db, &u, id).await.map_err(map_error)?;
    Ok(success(serde_json::json!({"message": "Webhook 订阅已删除"})))
}

pub async fn update(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, Json(r): Json<UpdateSubscriptionRequest>) -> Result<Json<ApiEnvelope<service::SubscriptionView>>, AppError> {
    Ok(success(service::update(&s.db, &u, id, r).await.map_err(map_error)?))
}

pub async fn test(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::fire_test(&s.db, &u, id).await.map_err(map_error)?;
    Ok(success(serde_json::json!({"message": "测试推送已入队"})))
}
