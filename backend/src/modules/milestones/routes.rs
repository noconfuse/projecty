use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, patch, post},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{project_key}/statuses", get(handlers::statuses).post(handlers::create_status))
        .route("/projects/{project_key}/statuses/order", patch(handlers::reorder_statuses))
        .route("/projects/{project_key}/statuses/{status_id}", patch(handlers::update_status))
        .route("/projects/{project_key}/statuses/{status_id}/delete", post(handlers::delete_status))
        .route("/projects/{project_key}/milestones", get(handlers::list).post(handlers::create))
        .route("/milestones/{id}", patch(handlers::update))
        .route("/milestones/{id}/delete", post(handlers::delete))
}
