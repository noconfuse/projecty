use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get};

pub fn routes() -> Router<AppState> {
    Router::new().route("/admin/kill-switch", get(handlers::get_kill_switch).post(handlers::toggle_kill_switch))
}
