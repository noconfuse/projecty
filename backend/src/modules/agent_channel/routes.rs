use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::{get, post}};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/agent/events", get(handlers::events))
        // 「我动了什么」的回执（增量游标），与上面那个「该我动手了」的触发源分工不同。
        .route("/agent/activity", get(handlers::activity))
        // agent 完成代码工作后声明归属（commit hash 幂等），写一条 operation_logs。
        .route("/agent/code-work", post(handlers::report_code_work))
}
