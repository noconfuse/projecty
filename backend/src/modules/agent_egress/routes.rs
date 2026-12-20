// SPDX-License-Identifier: LicenseRef-Projecty-Enterprise
use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get, routing::post};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/agent-egress/events", post(handlers::ingest).get(handlers::list))
        .route("/agent-run-traces", post(handlers::ingest_traces).get(handlers::list_traces))
        .route("/agent-run-traces/{run_id}", get(handlers::get_trace))
        .route("/agent-egress/agents/risk", get(handlers::agent_risk))
        .route("/agent-egress/key-risks", get(handlers::key_risks))
}
