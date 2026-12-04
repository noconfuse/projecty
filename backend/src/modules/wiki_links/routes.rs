use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, post},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tasks/{task_key}/wiki-links", get(handlers::list_task_links).post(handlers::add_link))
        .route("/tasks/{task_key}/wiki-links/{wiki_id}/delete", post(handlers::remove_link))
        .route("/wikis/{wiki_id}/task-links", get(handlers::list_wiki_task_links))
}
