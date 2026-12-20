use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, post},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/webhooks", get(handlers::list).post(handlers::create))
        .route("/webhooks/{id}", get(handlers::get).delete(handlers::delete).patch(handlers::update))
        .route("/webhooks/{id}/test", post(handlers::test))
}
