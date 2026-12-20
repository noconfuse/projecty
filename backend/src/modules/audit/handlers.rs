use axum::{
    Json,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey, TaskKey},
    },
    modules::{
        audit::service::{self, AnomalyListResponse, AnomalyQuery, AuditListResponse, AuditQuery},
        tasks::service::TaskView,
    },
    state::AppState,
};

fn map_error(error: service::AuditError) -> AppError {
    match error {
        service::AuditError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "日志目标不存在".to_owned(),
        },
        service::AuditError::Forbidden => AppError::access_denied("没有查看当前项目日志的权限"),
        service::AuditError::SuperAdminRequired => AppError {
            status: StatusCode::FORBIDDEN,
            code: "super_admin_required",
            message: "只有超级管理员可以导出全局操作日志".to_owned(),
        },
        service::AuditError::PreconditionFailed(msg) => AppError {
            status: StatusCode::CONFLICT,
            code: "precondition_failed",
            message: msg,
        },
        service::AuditError::Database(error) => {
            tracing::error!(?error, "audit operation failed");
            AppError::internal("操作日志服务暂时不可用")
        }
    }
}

pub async fn project_logs(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Query(query): Query<AuditQuery>,
) -> Result<Json<ApiEnvelope<AuditListResponse>>, AppError> {
    let response = service::project_logs(&state.db, &current_user, &project_key, &query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn export_project_logs(State(state): State<AppState>, current_user: CurrentUser, Path(project_key): Path<ProjectKey>) -> Result<impl IntoResponse, AppError> {
    let csv = service::export_project_logs(&state.db, &current_user, &project_key).await.map_err(map_error)?;
    Ok(csv_response(format!("project-{}-operation-logs.csv", project_key), csv))
}

pub async fn project_log_facets(State(state): State<AppState>, current_user: CurrentUser, Path(project_key): Path<ProjectKey>) -> Result<Json<ApiEnvelope<service::AuditFacetsResponse>>, AppError> {
    let response = service::project_log_facets(&state.db, &current_user, &project_key).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn task_logs(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Query(query): Query<AuditQuery>,
) -> Result<Json<ApiEnvelope<AuditListResponse>>, AppError> {
    let response = service::task_logs(&state.db, &current_user, &task_key, &query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn export_task_logs(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<impl IntoResponse, AppError> {
    let csv = service::export_task_logs(&state.db, &current_user, &task_key).await.map_err(map_error)?;
    Ok(csv_response(format!("task-{}-operation-logs.csv", task_key), csv))
}

pub async fn export_admin_logs(State(state): State<AppState>, current_user: CurrentUser) -> Result<impl IntoResponse, AppError> {
    let csv = service::export_admin_logs(&state.db, &current_user).await.map_err(map_error)?;
    Ok(csv_response("admin-operation-logs.csv".to_owned(), csv))
}

pub async fn admin_logs(State(state): State<AppState>, current_user: CurrentUser, Query(query): Query<AuditQuery>) -> Result<Json<ApiEnvelope<AuditListResponse>>, AppError> {
    let response = service::admin_logs(&state.db, &current_user, &query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn admin_logs_stats(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<Value>>, AppError> {
    let response = service::admin_logs_stats(&state.db, &current_user).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn admin_log_anomalies(State(state): State<AppState>, current_user: CurrentUser, Query(query): Query<AnomalyQuery>) -> Result<Json<ApiEnvelope<AnomalyListResponse>>, AppError> {
    let response = service::admin_log_anomalies(&state.db, &current_user, &query).await.map_err(map_error)?;
    Ok(success(response))
}

#[derive(Debug, Deserialize)]
pub struct RuleIgnoreInput {
    pub rule: String,
    pub project_id: Option<Uuid>,
    pub reason: Option<String>,
}

/// GET /admin/rule-ignores —— 已忽略规则（超管全量；项目经理只看全局 + 自管项目）。
pub async fn list_rule_ignores(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<Vec<super::rule_ignores::RuleIgnoreView>>>, AppError> {
    let items = super::rule_ignores::list_rule_ignores(&state.db, &current_user).await.map_err(map_error)?;
    Ok(success(items))
}

/// POST /admin/rule-ignores —— 忽略某规则（项目级 = 该项目 manager 或超管；全局 = 仅超管）。
pub async fn create_rule_ignore(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Json(input): Json<RuleIgnoreInput>,
) -> Result<Json<ApiEnvelope<super::rule_ignores::RuleIgnoreView>>, AppError> {
    let view = super::rule_ignores::create_rule_ignore(&state.db, &current_user, input.rule, input.project_id, input.reason)
        .await
        .map_err(map_error)?;
    Ok(success(view))
}

/// DELETE /admin/rule-ignores/:id —— 取消忽略。
pub async fn delete_rule_ignore(State(state): State<AppState>, current_user: CurrentUser, Path(ignore_id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    super::rule_ignores::delete_rule_ignore(&state.db, &current_user, ignore_id).await.map_err(map_error)?;
    Ok(success(serde_json::json!({ "deleted": true })))
}

/// GET /admin/audit/integrity —— 审计完整性状态 (hash 链 + Kill Switch)。
/// 只读全局缓存, 不触发全表重算; 数据新鲜度依赖「最后一次启动时校验」。
pub async fn admin_audit_integrity(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<Value>>, AppError> {
    if !current_user.system_role.is_super_admin() {
        return Err(AppError::forbidden("仅超级管理员可查看审计完整性".to_owned()));
    }
    let response = service::admin_audit_integrity(&state.db).await.map_err(map_error)?;
    Ok(success(response))
}

fn csv_response(filename: String, csv: String) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}\"", filename)),
        ],
        csv,
    )
}

#[derive(Debug, Deserialize)]
pub struct ReviewLogRequest {
    pub review_status: String,
    pub review_note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ReviewLogResponse {
    pub id: Uuid,
    pub review_status: String,
    pub review_note: Option<String>,
    pub reviewed_by: Option<Uuid>,
    pub reviewed_at: Option<DateTime<Utc>>,
}

pub async fn review_log(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(log_id): Path<Uuid>,
    Json(body): Json<ReviewLogRequest>,
) -> Result<Json<ApiEnvelope<ReviewLogResponse>>, AppError> {
    service::review_log(&state.db, &current_user, log_id, &body.review_status, body.review_note.clone())
        .await
        .map_err(map_error)?;

    Ok(success(ReviewLogResponse {
        id: log_id,
        review_status: body.review_status,
        review_note: body.review_note,
        reviewed_by: Some(current_user.user_id),
        reviewed_at: Some(chrono::Utc::now()),
    }))
}

#[derive(Debug, Deserialize)]
pub struct RevertLogRequest {
    /// 可选的撤回原因,写入原日志的 review_note
    pub note: Option<String>,
}

pub async fn revert_log(State(state): State<AppState>, current_user: CurrentUser, Path(log_id): Path<Uuid>, body: Option<Json<RevertLogRequest>>) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let note = body.and_then(|Json(b)| b.note);
    let task_view = service::revert_log(&state.db, &current_user, log_id, note).await.map_err(map_error)?;
    Ok(success(task_view))
}
