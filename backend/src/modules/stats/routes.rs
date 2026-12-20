use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/stats/overview", get(handlers::overview))
        .route("/stats/overview/efficiency", get(handlers::overview_efficiency))
        .route("/stats/project/{project_key}/summary", get(handlers::project_summary))
        .route("/stats/project/{project_key}/efficiency", get(handlers::project_efficiency))
        .route("/stats/project/{project_key}/period/{period_id}/summary", get(handlers::period_summary))
}
