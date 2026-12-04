use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, post},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tasks/{task_key}/handovers", get(handlers::list).post(handlers::create))
        .route("/tasks/{task_key}/handovers/{handover_id}/delete", post(handlers::remove))
}
