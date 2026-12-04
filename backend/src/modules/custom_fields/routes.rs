use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get};

pub fn routes() -> Router<AppState> {
    Router::new()
        // 项目级：字段定义 CRUD
        .route("/projects/{project_key}/custom-fields", get(handlers::list_fields).post(handlers::create_field))
        .route(
            "/projects/{project_key}/custom-fields/{field_id}",
            get(handlers::get_field).patch(handlers::update_field).post(handlers::delete_field),
        )
        // 任务级：值读写
        .route("/tasks/{task_key}/custom-fields", get(handlers::list_task_values).post(handlers::upsert_task_values))
}
