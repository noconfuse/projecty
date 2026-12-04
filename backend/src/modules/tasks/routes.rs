use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, post},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{project_key}/tasks", get(handlers::list_project_tasks).post(handlers::create_project_task))
        .route("/task-chains/templates", get(handlers::list_chain_templates))
        .route("/projects/{project_key}/task-chains/instantiate", post(handlers::instantiate_task_chain))
        .route("/projects/{project_key}/decompositions/validate", post(handlers::validate_decomposition))
        .route("/projects/{project_key}/decompositions/confirm", post(handlers::confirm_decomposition))
        .route("/tasks", get(handlers::list_cross_project_tasks))
        .route("/tasks/deleted", get(handlers::list_all_deleted_tasks))
        .route("/tasks/{task_key}", get(handlers::detail).patch(handlers::update))
        .route("/tasks/{task_key}/transition", post(handlers::transition))
        .route("/tasks/{task_key}/move", post(handlers::move_task))
        .route("/tasks/{task_key}/schedule-impact", get(handlers::schedule_impact))
        .route("/tasks/{task_key}/delete", post(handlers::delete))
        .route("/tasks/{task_key}/restore", post(handlers::restore))
        .route("/tasks/{task_key}/purge", post(handlers::purge))
        .route("/tasks/{task_key}/subtasks", get(handlers::subtasks).post(handlers::create_subtask))
        .route("/projects/{project_key}/labels", get(handlers::list_project_labels))
        .route("/tasks/{task_key}/labels", post(handlers::add_task_label))
        .route("/tasks/{task_key}/labels/{label_id}/delete", post(handlers::remove_task_label))
        .route("/tasks/{task_key}/dependencies", get(handlers::list_dependencies).post(handlers::add_dependency))
        .route("/tasks/{task_key}/dependencies/{dependency_id}/delete", post(handlers::remove_dependency))
        .route("/tasks/{task_key}/copy", post(handlers::copy_task))
        .route("/tasks/{task_key}/defer", post(handlers::defer_task))
        .route("/projects/{project_key}/tasks/deleted", get(handlers::list_deleted_tasks))
        .route("/projects/{project_key}/task-dependencies", get(handlers::list_project_dependencies))
        .route("/projects/{project_key}/tasks/export", get(handlers::export_project_tasks))
        .route("/projects/{project_key}/tasks/import", post(handlers::import_project_tasks))
        // L2 高危变更审批（仅 Web 会话，见 handlers 注释）
        .route("/pending-changes", get(handlers::list_pending_changes))
        // 单条查询对 API Key 开放（Agent 轮询自己的单据），审批动作仍仅 Web 会话
        .route("/pending-changes/{change_id}", get(handlers::get_pending_change))
        .route("/pending-changes/{change_id}/approve", post(handlers::approve_pending_change))
        .route("/pending-changes/{change_id}/reject", post(handlers::reject_pending_change))
}
