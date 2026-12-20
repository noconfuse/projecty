use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{delete, get, post},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{project_key}/logs", get(handlers::project_logs))
        .route("/projects/{project_key}/logs/facets", get(handlers::project_log_facets))
        .route("/projects/{project_key}/logs/export", get(handlers::export_project_logs))
        .route("/tasks/{task_key}/logs", get(handlers::task_logs))
        .route("/tasks/{task_key}/logs/export", get(handlers::export_task_logs))
        .route("/admin/operation-logs", get(handlers::admin_logs))
        .route("/admin/operation-logs/stats", get(handlers::admin_logs_stats))
        .route("/admin/operation-logs/anomalies", get(handlers::admin_log_anomalies))
        .route("/admin/rule-ignores", get(handlers::list_rule_ignores).post(handlers::create_rule_ignore))
        .route("/admin/rule-ignores/{ignore_id}", delete(handlers::delete_rule_ignore))
        .route("/admin/audit/integrity", get(handlers::admin_audit_integrity))
        .route("/admin/operation-logs/export", get(handlers::export_admin_logs))
        .route("/operation-logs/{log_id}/review", post(handlers::review_log))
        .route("/operation-logs/{log_id}/revert", post(handlers::revert_log))
}
