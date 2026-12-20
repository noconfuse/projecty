use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/version", get(handlers::version))
        .route("/capabilities", get(handlers::capabilities))
}
