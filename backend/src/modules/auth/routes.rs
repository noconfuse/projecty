use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{delete, get, patch, post},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(handlers::login))
        .route("/auth/refresh", post(handlers::refresh))
        .route("/auth/logout", post(handlers::logout))
        // 助手内置浏览器免登录：换票（API Key 认证）+ 用票换会话（无需登录态）。
        .route("/auth/agent-ticket", post(handlers::agent_ticket))
        .route("/auth/agent-exchange", post(handlers::agent_exchange))
        .route("/auth/demo-accounts", get(handlers::demo_accounts))
        .route("/me", get(handlers::me).patch(handlers::update_profile))
        .route("/me/password", patch(handlers::change_password))
        .route("/me/onboarding/done", post(handlers::complete_onboarding))
        .route("/me/onboarding", patch(handlers::update_onboarding))
        .route("/me/onboarding/reset", post(handlers::reset_onboarding))
        .route("/me/api-keys", get(handlers::list_my_api_keys).post(handlers::create_my_api_key))
        .route("/me/api-keys/{key_id}", delete(handlers::delete_my_api_key))
        .route("/me/api-keys/{key_id}/revoke", post(handlers::revoke_my_api_key))
        .route("/me/api-keys/{key_id}/reveal", get(handlers::reveal_my_api_key))
        .route("/me/api-keys/{key_id}/require-approval", post(handlers::set_my_api_key_require_approval))
}
