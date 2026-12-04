use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, post},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me/notification-settings", get(handlers::get_my_settings).patch(handlers::update_my_settings))
        .route("/admin/smtp", get(handlers::get_smtp).patch(handlers::update_smtp))
        .route("/admin/smtp/test", post(handlers::test_smtp))
}
