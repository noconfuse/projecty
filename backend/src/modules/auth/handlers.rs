use axum::{Json, extract::Path, extract::State};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, RequestSource, SessionUser},
    },
    modules::auth::agent_ticket as agent_tickets,
    modules::auth::api_keys_service::{self, ApiKeyView, CreateApiKeyRequest, CreatedApiKey, SetRequireApprovalRequest},
    modules::auth::service::{self, AuthSession, ChangePasswordRequest, DemoAccountsResponse, LoginRequest, MeResponse, RefreshTokenRequest, UpdateOnboardingRequest, UpdateProfileRequest},
    state::AppState,
};

pub async fn login(State(state): State<AppState>, Json(request): Json<LoginRequest>) -> Result<Json<ApiEnvelope<AuthSession>>, AppError> {
    let session = service::login(&state.db, &state.config, &state.login_guard, &request.account, &request.password).await?;
    Ok(success(session))
}

#[derive(Serialize)]
pub struct AgentTicketResponse {
    pub ticket: String,
    pub expires_in: i64,
}

/// `POST /auth/agent-ticket` —— 用 API Key 换一张**一次性登录票据**。
///
/// 只给「助手替人打开网页」用：agentd 拿连接的 API Key 换票，前端拿票换会话，
/// 助手内置的浏览器里就不用再登一次（见 `agent_ticket` 模块头）。
///
/// ⚠️ 只认 API Key：浏览器会话本来就有登录态，不需要票；放开等于多一个
///    「会话 → 票 → 会话」的环，没有用处。
pub async fn agent_ticket(current_user: CurrentUser) -> Result<Json<ApiEnvelope<AgentTicketResponse>>, AppError> {
    if current_user.request_source == RequestSource::Web {
        return Err(AppError::forbidden("这个接口只接受 API Key"));
    }
    Ok(success(AgentTicketResponse {
        ticket: agent_tickets::issue(current_user.user_id),
        expires_in: agent_tickets::TTL_SECONDS,
    }))
}

#[derive(Deserialize)]
pub struct AgentExchangeRequest {
    pub ticket: String,
}

/// `POST /auth/agent-exchange` —— 拿票换一份正常会话。
///
/// **不需要**登录态：票本身就是凭证（5 分钟、用一次即焚）。
pub async fn agent_exchange(State(state): State<AppState>, Json(request): Json<AgentExchangeRequest>) -> Result<Json<ApiEnvelope<AuthSession>>, AppError> {
    let user_id = agent_tickets::redeem(&request.ticket).ok_or_else(|| AppError::unauthorized("登录票据无效或已过期"))?;
    let session = service::session_for_user(&state.db, &state.config, user_id).await?;
    Ok(success(session))
}

pub async fn refresh(State(state): State<AppState>, Json(request): Json<RefreshTokenRequest>) -> Result<Json<ApiEnvelope<AuthSession>>, AppError> {
    let session = service::refresh(&state.db, &state.config, &request.refresh_token).await?;
    Ok(success(session))
}

/// 登录页「演示账号」面板(公开):未配置时 enabled=false,前端不渲染。
pub async fn demo_accounts(State(state): State<AppState>) -> Result<Json<ApiEnvelope<DemoAccountsResponse>>, AppError> {
    Ok(success(service::demo_accounts(&state.config)))
}

pub async fn logout(State(state): State<AppState>, Json(request): Json<RefreshTokenRequest>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::logout(&state.db, &state.config, &request.refresh_token).await?;
    Ok(success(serde_json::json!({ "message": "已退出登录" })))
}

pub async fn me(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<MeResponse>>, AppError> {
    #[allow(unused_mut)]
    let mut response = service::me(&state.db, current_user.user_id).await?;
    #[cfg(feature = "demo")]
    {
        response.demo_mode = state.config.demo_mode;
    }
    Ok(success(response))
}

pub async fn update_profile(State(state): State<AppState>, current_user: CurrentUser, Json(request): Json<UpdateProfileRequest>) -> Result<Json<ApiEnvelope<MeResponse>>, AppError> {
    #[allow(unused_mut)]
    let mut response = service::update_profile(&state.db, &current_user, request).await?;
    #[cfg(feature = "demo")]
    {
        response.demo_mode = state.config.demo_mode;
    }
    Ok(success(response))
}

pub async fn complete_onboarding(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<MeResponse>>, AppError> {
    #[allow(unused_mut)]
    let mut response = service::complete_onboarding(&state.db, current_user.user_id).await?;
    #[cfg(feature = "demo")]
    {
        response.demo_mode = state.config.demo_mode;
    }
    Ok(success(response))
}

pub async fn update_onboarding(State(state): State<AppState>, current_user: CurrentUser, Json(request): Json<UpdateOnboardingRequest>) -> Result<Json<ApiEnvelope<MeResponse>>, AppError> {
    #[allow(unused_mut)]
    let mut response = service::update_onboarding_state(&state.db, current_user.user_id, request).await?;
    #[cfg(feature = "demo")]
    {
        response.demo_mode = state.config.demo_mode;
    }
    Ok(success(response))
}

pub async fn reset_onboarding(State(state): State<AppState>, current_user: CurrentUser) -> Result<Json<ApiEnvelope<MeResponse>>, AppError> {
    #[allow(unused_mut)]
    let mut response = service::reset_onboarding(&state.db, current_user.user_id).await?;
    #[cfg(feature = "demo")]
    {
        response.demo_mode = state.config.demo_mode;
    }
    Ok(success(response))
}

pub async fn change_password(State(state): State<AppState>, current_user: SessionUser, Json(request): Json<ChangePasswordRequest>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::change_password(&state.db, current_user.user_id, &request.current_password, &request.new_password).await?;
    // 本人改密成功：旧密码已作废，账号上累积的失败计数/退避一并清掉。
    // 不清的话，用户改完密码仍可能因为改之前连错 5 次而被继续退避挡在外面。
    state.login_guard.clear(&current_user.account);
    Ok(success(serde_json::json!({ "message": "密码已修改，请重新登录" })))
}

fn map_key_error(e: api_keys_service::ApiKeyError) -> AppError {
    use api_keys_service::ApiKeyError;
    match e {
        ApiKeyError::NotFound => AppError {
            status: axum::http::StatusCode::NOT_FOUND,
            code: "not_found",
            message: "API Key 不存在".to_owned(),
        },
        ApiKeyError::Forbidden => AppError::forbidden("没有权限操作该 API Key"),
        ApiKeyError::InvalidInput(m) => AppError::bad_request(m),
        ApiKeyError::Database(e) => {
            tracing::error!(?e, "api_keys db error");
            AppError::internal("API Key 服务暂时不可用")
        }
        _ => AppError::internal("API Key 服务暂时不可用"),
    }
}

pub async fn list_my_api_keys(State(state): State<AppState>, current_user: SessionUser) -> Result<Json<ApiEnvelope<Vec<ApiKeyView>>>, AppError> {
    let keys = api_keys_service::list_api_keys(&state.db, current_user.user_id).await.map_err(map_key_error)?;
    Ok(success(keys))
}

pub async fn create_my_api_key(State(state): State<AppState>, current_user: SessionUser, Json(request): Json<CreateApiKeyRequest>) -> Result<Json<ApiEnvelope<CreatedApiKey>>, AppError> {
    let key = api_keys_service::create_api_key(&state.db, &current_user.0, request).await.map_err(map_key_error)?;
    Ok(success(key))
}

pub async fn revoke_my_api_key(State(state): State<AppState>, current_user: SessionUser, Path(key_id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    api_keys_service::revoke_api_key(&state.db, &current_user.0, key_id).await.map_err(map_key_error)?;
    Ok(success(serde_json::json!({ "message": "API Key 已吊销" })))
}

/// 回显某把 API Key 的明文（仅本人 / 超管）。解密在服务端做，不落日志。
pub async fn reveal_my_api_key(State(state): State<AppState>, current_user: SessionUser, Path(key_id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    let plain = api_keys_service::reveal_api_key(&state.db, &current_user.0, key_id).await.map_err(map_key_error)?;
    Ok(success(serde_json::json!({ "key": plain })))
}

pub async fn delete_my_api_key(State(state): State<AppState>, current_user: SessionUser, Path(key_id): Path<Uuid>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    api_keys_service::delete_api_key(&state.db, &current_user.0, key_id).await.map_err(map_key_error)?;
    Ok(success(serde_json::json!({ "message": "API Key 已删除" })))
}

/// 开关某把 API Key 的「高危变更需审批」（L2，无人值守场景专用）。
pub async fn set_my_api_key_require_approval(
    State(state): State<AppState>,
    current_user: SessionUser,
    Path(key_id): Path<Uuid>,
    Json(request): Json<SetRequireApprovalRequest>,
) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    api_keys_service::set_require_approval(&state.db, &current_user.0, key_id, request.enabled)
        .await
        .map_err(map_key_error)?;
    Ok(success(serde_json::json!({ "require_approval_for_high_risk": request.enabled })))
}
