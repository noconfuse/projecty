use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, post},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/project-templates", get(handlers::list).post(handlers::create))
        .route("/project-templates/{id}", get(handlers::get).post(handlers::delete))
        .route("/project-templates/{id}/apply", post(handlers::apply))
        .route("/projects/{project_key}/save-as-template", post(handlers::save_from_project))
}
