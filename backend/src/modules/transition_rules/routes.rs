use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get};

pub fn routes() -> Router<AppState> {
    Router::new()
        // 规则列表（只读，写入口只有矩阵策略）: /api/v1/projects/:project_id/transition-rules
        .route("/projects/{project_id}/transition-rules", get(handlers::list_project_rules))
        // 矩阵策略: /api/v1/projects/:project_id/transition-rules/matrix
        .route(
            "/projects/{project_id}/transition-rules/matrix",
            get(handlers::get_project_matrix_policy).put(handlers::apply_project_matrix_policy),
        )
}
