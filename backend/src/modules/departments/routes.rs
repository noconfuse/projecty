use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, patch, post},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/departments", get(handlers::list).post(handlers::create))
        .route("/departments/mine", get(handlers::mine))
        // ⚠️ 静态段与 `/departments/{department_id}` 并存是安全的：matchit 静态优先，
        //    而且那个是 patch-only —— 与 `/departments/mine` 同一套情形。
        .route("/departments/org-tree", get(handlers::org_tree))
        .route("/departments/{department_id}", patch(handlers::update))
        .route("/departments/{department_id}/delete", post(handlers::delete))
        .route("/departments/{department_id}/projects", get(handlers::projects))
        .route("/departments/{department_id}/users", get(handlers::members))
}
