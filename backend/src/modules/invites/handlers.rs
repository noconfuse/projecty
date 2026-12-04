use axum::{
    Json,
    extract::{Path, Query, State},
};
use uuid::Uuid;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    modules::auth::service::AuthSession,
    modules::invites::service::{
        self, AcceptRequest, AcceptView, CreateInviteRequest, InviteListResponse, InviteView, RegisterRequest, ResolveQuery, ResolveView,
    },
    state::AppState,
};

fn map_error(error: service::InviteError) -> AppError {
    match error {
        service::InviteError::Forbidden => AppError::access_denied("没有权限操作生成邀请链接"),
        service::InviteError::NotFound => AppError::not_found("邀请链接不存在"),
        // 公开端点统一 404：不区分不存在/已吊销/已过期，防 token 探测
        service::InviteError::InvalidLink => AppError::not_found("邀请链接已失效或不存在"),
        service::InviteError::InvalidInput(message) => AppError::bad_request(message),
        service::InviteError::Conflict(message) => AppError::conflict(message),
        service::InviteError::Database(error) => {
            tracing::error!(?error, "invite operation failed");
            AppError::internal("邀请服务暂时不可用")
        }
        service::InviteError::Auth(error) => {
            tracing::error!(?error, "invite registration session issue failed");
            AppError::internal("注册成功但登录会话签发失败，请直接登录")
        }
    }
}

/// 创建邀请链接。用 `CurrentUser`（Bearer JWT 或 API Key 均可）。
/// ⚠️ 2026-10-10 从 `SessionUser` 放宽：生成/查看/吊销邀请链接与「创建成员」不是一回事——
///    它只是发一个自助注册链接出去（建号走公开注册页、固定 user 角色、自己设密码），
///    普通成员本来在 UI 就能生成自己部门的邀请链接，给 API Key（MCP）是同一能力换入口，
///    不放大任何权限。权限仍由 service 校验（超管→任意部门；普通成员→只能邀自己所属部门）。
pub async fn create(State(state): State<AppState>, current_user: CurrentUser, Json(request): Json<CreateInviteRequest>) -> Result<Json<ApiEnvelope<InviteView>>, AppError> {
    let view = service::create_invite(&state.db, &current_user, request).await.map_err(map_error)?;
    Ok(success(view))
}

/// 邀请链接列表：普通成员只看自己创建的，超管看全部。
pub async fn list(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<InviteListResponse>>, AppError> {
    let response = service::list_invites(&state.db, &current_user).await.map_err(map_error)?;
    Ok(success(response))
}

/// 吊销：创建者本人或超管；幂等。
pub async fn revoke(State(state): State<AppState>, current_user: CurrentUser, Path(invite_id): Path<Uuid>) -> Result<Json<ApiEnvelope<InviteView>>, AppError> {
    let view = service::revoke_invite(&state.db, &current_user, invite_id).await.map_err(map_error)?;
    Ok(success(view))
}

/// 公开端点（与 login 同模式：不声明身份提取器）。注册页加载时确认链接有效。
pub async fn resolve(State(state): State<AppState>, Query(query): Query<ResolveQuery>) -> Result<Json<ApiEnvelope<ResolveView>>, AppError> {
    let view = service::resolve_invite(&state.db, &query.token).await.map_err(map_error)?;
    Ok(success(view))
}

/// 公开端点：自助注册，成功直接返回登录会话。
pub async fn register(State(state): State<AppState>, Json(request): Json<RegisterRequest>) -> Result<Json<ApiEnvelope<AuthSession>>, AppError> {
    let session = service::register_with_invite(&state.db, &state.config, request).await.map_err(map_error)?;
    Ok(success(session))
}

/// 已登录用户接受邀请：用当前账号加入链接绑定的部门，不新建账号。
/// 与 register 的区别只在这里要求身份——老成员调岗、跨部门协作走这条。
pub async fn accept(State(state): State<AppState>, current_user: CurrentUser, Json(request): Json<AcceptRequest>) -> Result<Json<ApiEnvelope<AcceptView>>, AppError> {
    let view = service::accept_invite(&state.db, &current_user, &request.token).await.map_err(map_error)?;
    Ok(success(view))
}
