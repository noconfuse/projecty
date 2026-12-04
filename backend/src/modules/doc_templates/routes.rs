use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, patch},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/doc-templates", get(handlers::list).post(handlers::create))
        .route("/doc-templates/{id}", patch(handlers::update).delete(handlers::delete))
}
