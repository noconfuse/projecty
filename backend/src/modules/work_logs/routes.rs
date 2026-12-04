use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/work-logs", get(handlers::list).post(handlers::create))
        .route("/projects/{project_key}/work-logs", get(handlers::list_by_project))
        .route("/tasks/{task_key}/work-logs", get(handlers::list_by_task))
}
