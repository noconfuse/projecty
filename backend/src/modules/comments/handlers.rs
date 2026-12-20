use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, TaskKey},
    },
    modules::comments::service::{self, CommentListResponse, CommentView, CreateCommentRequest, DeleteCommentRequest},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::Deserialize;
use uuid::Uuid;

/// 评论列表分页参数（与 projects/users 等列表同一套约定）。
#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

fn map_error(e: service::CommentError) -> AppError {
    match e {
        service::CommentError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "任务或评论不存在".to_owned(),
        },
        service::CommentError::Forbidden => AppError::access_denied("没有当前任务的操作权限"),
        service::CommentError::InvalidInput(m) => AppError::bad_request(m),
        service::CommentError::Database(e) => {
            tracing::error!(?e, "comment operation failed");
            AppError::internal("评论服务暂时不可用")
        }
    }
}
pub async fn list(State(s): State<AppState>, u: CurrentUser, Path(k): Path<TaskKey>, Query(q): Query<ListQuery>) -> Result<Json<ApiEnvelope<CommentListResponse>>, AppError> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(30);
    Ok(success(service::list(&s.db, &u, &k, page, page_size).await.map_err(map_error)?))
}
pub async fn create(State(s): State<AppState>, u: CurrentUser, Path(k): Path<TaskKey>, Json(r): Json<CreateCommentRequest>) -> Result<Json<ApiEnvelope<CommentView>>, AppError> {
    Ok(success(service::create(&s.db, &u, &k, r).await.map_err(map_error)?))
}
pub async fn delete(State(s): State<AppState>, u: CurrentUser, Path(id): Path<Uuid>, request: Option<Json<DeleteCommentRequest>>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete(&s.db, &u, id, request.map(|Json(v)| v).unwrap_or(DeleteCommentRequest { reason: None }))
        .await
        .map_err(map_error)?;
    Ok(success(serde_json::json!({"message":"评论已删除"})))
}
