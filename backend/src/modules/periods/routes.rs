use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, patch, post},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{project_key}/periods", get(handlers::list).post(handlers::create))
        .route("/periods/{id}", patch(handlers::update))
        .route("/periods/{id}/start", post(handlers::start))
        .route("/periods/{id}/close", post(handlers::close))
        .route("/periods/{id}/defer-tasks", post(handlers::defer_tasks))
        .route("/periods/{id}/delete", post(handlers::delete))
}
