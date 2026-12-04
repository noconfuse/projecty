use super::handlers;
use crate::state::AppState;
use axum::{
    Router,
    routing::{get, post},
};

/// 邀请链接路由。
/// - 管理端点（创建/列表/吊销）：handler 声明 `CurrentUser`，Bearer JWT 与 API Key 均可用。
///   2026-10-10 从 `SessionUser` 放宽：生成/查看/吊销邀请链接是「发一个自助注册链接」，
///   与「创建成员」不是一回事，普通成员本来就能建自己部门的邀请；权限由 service 校验
///   （超管→任意部门；普通成员→只能邀自己所属部门）。
/// - resolve / register：公开端点，handler 不声明身份提取器（与 login 同一模式）。
/// - accept：需要已登录身份（`CurrentUser`），已注册用户用现有账号加入部门，不新建账号。
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/invites", post(handlers::create).get(handlers::list))
        .route("/invites/{invite_id}/revoke", post(handlers::revoke))
        .route("/invites/resolve", get(handlers::resolve))
        .route("/invites/register", post(handlers::register))
        .route("/invites/accept", post(handlers::accept))
}
