use crate::{config::SERVER_VERSION, modules, state::AppState};
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;

/// 企业版专属路由。社区版构建返回空 Router——这些接口（出站审计上报、
/// E 系列风险判定、Key 风险处置台）的判定逻辑不进社区版二进制。
fn enterprise_routes() -> Router<AppState> {
    #[cfg(feature = "enterprise")]
    {
        modules::agent_egress::routes::routes()
    }
    #[cfg(not(feature = "enterprise"))]
    {
        Router::new()
    }
}

pub fn api_router() -> Router<AppState> {
    Router::new().route("/healthz", get(healthz)).nest(
        "/api/v1",
        Router::new()
            .merge(modules::admin::routes::routes())
            .merge(modules::agent_channel::routes::routes())
            .merge(enterprise_routes())
            .merge(modules::agent_skills::routes::routes())
            .merge(modules::auth::routes::routes())
            .merge(modules::attachments::routes::routes())
            .merge(modules::departments::routes::routes())
            .merge(modules::doc_templates::routes::routes())
            .merge(modules::email::routes::routes())
            .merge(modules::invites::routes::routes())
            .merge(modules::projects::routes::routes())
            .merge(modules::tasks::routes::routes())
            .merge(modules::handovers::routes::routes())
            .merge(modules::milestones::routes::routes())
            .merge(modules::periods::routes::routes())
            .merge(modules::notifications::routes::routes())
            .merge(modules::comments::routes::routes())
            .merge(modules::audit::routes::routes())
            .merge(modules::search::routes::routes())
            .merge(modules::users::routes::routes())
            .merge(modules::work_logs::routes::routes())
            .merge(modules::webhooks::routes::routes())
            .merge(modules::stats::routes::routes())
            .merge(modules::custom_fields::routes::routes())
            .merge(modules::project_templates::routes::routes())
            .merge(modules::transition_rules::routes::routes())
            .merge(modules::wiki::routes::routes())
            .merge(modules::wiki_links::routes::routes())
            .merge(modules::system::routes::routes()),
    )
}
/// 存活 + 就绪检查。
///
/// `status` 只表示进程活着；`db` 才是「现在能不能用」—— 数据库断掉时进程照样在跑，
/// 用户看到的是每个接口 500。部署编排与探针靠这两个字段做健康门禁，
/// 所以这里必须真的探一次库，不能只回常量。
async fn healthz(State(state): State<AppState>) -> Response {
    let db_ok = state.db.ping().await.is_ok();
    let status = if db_ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (status, Json(json!({
        "status": if db_ok { "ok" } else { "degraded" },
        "service": "projecty-api",
        "version": SERVER_VERSION,
        "db": db_ok,
    })))
        .into_response()
}
