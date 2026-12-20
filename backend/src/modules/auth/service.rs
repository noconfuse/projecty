//! 本地账号密码、密码哈希校验、JWT 签发和 refresh token 生命周期。

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use chrono::{Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use projecty_entity::{jwt_refresh_tokens, users};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Instant;
use uuid::Uuid;

use crate::modules::auth::login_guard::{LoginGuard, Verdict};
use crate::{config::Config, domain::permissions::SystemRole, http::extractors::CurrentUser};

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("invalid account or password")]
    InvalidCredentials,
    /// 连续失败过多，需要退避。`u64` = 剩余等待秒数。
    #[error("too many login attempts")]
    TooManyAttempts(u64),
    #[error("invalid or expired token")]
    InvalidToken,
    #[error("user is inactive")]
    InactiveUser,
    #[error("invalid system role in database")]
    InvalidSystemRole,
    #[error("password does not meet the required format")]
    InvalidPassword,
    #[error("invalid profile input: {0}")]
    InvalidInput(String),
    #[error("email is already in use")]
    EmailAlreadyUsed,
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("token error: {0}")]
    Token(#[from] jsonwebtoken::errors::Error),
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub account: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct RefreshTokenRequest {
    pub refresh_token: String,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: String,
    pub email: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AuthSession {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: &'static str,
    pub expires_in: u64,
}

#[derive(Debug, Serialize)]
pub struct MeResponse {
    pub id: Uuid,
    pub account: String,
    pub display_name: String,
    pub email: Option<String>,
    pub system_role: SystemRole,
    /// 首登强制改密标记:为 true 时前端只渲染改密页,后端同时只放行 /me 与 /me/password。
    pub must_change_password: bool,
    /// 新手引导完成时间;为空时前端为成员展示悬浮导览。
    pub onboarded_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 引导进度状态(JSON 对象):清单折叠/跳过、各页导览完成标记等,由 PATCH /me/onboarding 浅合并维护。
    pub onboarding_state: serde_json::Value,
    /// Demo 模式标志:仅 `--features demo` 构建时存在;前端据此隐藏敏感菜单。
    #[cfg(feature = "demo")]
    #[serde(default)]
    pub demo_mode: bool,
}

/// 登录页「演示账号」面板(公开端点):仅当运维同时配置
/// `PROJECTY_DEMO_PASSWORD` 与 `PROJECTY_DEMO_ACCOUNTS` 时 enabled=true 并回显内容;
/// 否则 enabled=false、字段为空,前端不渲染面板(用户交付默认形态)。
#[derive(Debug, Serialize)]
pub struct DemoAccountsResponse {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub accounts: Vec<DemoAccountView>,
}

#[derive(Debug, Serialize)]
pub struct DemoAccountView {
    pub account: String,
    pub label: String,
}

pub fn demo_accounts(config: &crate::config::Config) -> DemoAccountsResponse {
    let enabled = config.demo_password.is_some() && !config.demo_accounts.is_empty();
    DemoAccountsResponse {
        enabled,
        password: if enabled { config.demo_password.clone() } else { None },
        accounts: if enabled {
            config
                .demo_accounts
                .iter()
                .map(|(account, label)| DemoAccountView {
                    account: account.clone(),
                    label: label.clone(),
                })
                .collect()
        } else {
            Vec::new()
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JwtClaims {
    pub sub: String,
    pub account: String,
    pub system_role: SystemRole,
    pub token_type: TokenType,
    /// 签发时从 users.must_change_password 带入(登录与续期都会读用户行,零额外查询)。
    /// default 是为了兼容本功能上线前签发的旧 token —— 没有该字段按 false 处理。
    #[serde(default)]
    pub must_change_password: bool,
    pub iss: String,
    pub iat: usize,
    pub exp: usize,
    pub jti: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TokenType {
    Access,
    Refresh,
}

pub fn hash_password(password: &str) -> Result<String, AuthError> {
    if password.is_empty() {
        return Err(AuthError::InvalidPassword);
    }
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|_| AuthError::InvalidPassword)
}

pub fn verify_password(password: &str, password_hash: &str) -> bool {
    PasswordHash::new(password_hash)
        .map(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
        .unwrap_or(false)
}

pub async fn login(db: &DatabaseConnection, config: &Config, guard: &LoginGuard, account: &str, password: &str) -> Result<AuthSession, AuthError> {
    let account = account.trim();
    let now = Instant::now();
    // 退避检查放在查库之前：被打爆时连 Argon2 与 DB 都不必碰。
    if let Verdict::RetryAfter(remaining) = guard.check(account, now) {
        return Err(AuthError::TooManyAttempts(remaining.as_secs().max(1)));
    }

    let user = users::Entity::find()
        .filter(users::Column::Account.eq(account))
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .filter(|user| verify_password(password, &user.password_hash));

    let Some(user) = user else {
        let verdict = guard.record_failure(account, now);
        // 失败尝试写审计：登录时还没有身份，用匿名 actor（user_id=nil，与后台 worker 同口径）。
        // 审计写失败不能改变登录的错误语义，记 warn 即可。
        let actor = CurrentUser {
            user_id: Uuid::nil(),
            account: account.to_owned(),
            system_role: SystemRole::User,
            user_type: crate::http::extractors::UserType::Human,
            api_key_id: None,
            api_key_require_approval: false,
            request_source: crate::http::extractors::RequestSource::Web,
            audit_ctx: None,
        };
        let detail = match verdict {
            Verdict::Allow => serde_json::json!({ "reason": "invalid_credentials" }),
            Verdict::RetryAfter(d) => serde_json::json!({ "reason": "locked", "retry_after_secs": d.as_secs() }),
        };
        if let Err(e) = crate::modules::audit::writer::insert(
            db,
            &actor,
            crate::modules::audit::writer::AuditLogParams {
                module: "auth",
                action: "login_failed".to_owned(),
                project_id: None,
                task_id: None,
                target_type: "account".to_owned(),
                target_id: None,
                summary: format!("账号 {account} 登录失败"),
                diff: Some(detail),
                snapshot: None,
                output_snapshot: None,
                result: Some("blocked"),
            },
        )
        .await
        {
            tracing::warn!(error = %e, %account, "login failure audit write failed");
        }
        return Err(match verdict {
            Verdict::Allow => AuthError::InvalidCredentials,
            Verdict::RetryAfter(d) => AuthError::TooManyAttempts(d.as_secs().max(1)),
        });
    };

    guard.record_success(account);
    let role = parse_system_role(&user.system_role)?;
    let txn = db.begin().await?;
    let session = issue_session(&txn, config, &user, role, true).await?;
    txn.commit().await?;
    Ok(session)
}

pub async fn refresh(db: &DatabaseConnection, config: &Config, refresh_token: &str) -> Result<AuthSession, AuthError> {
    let claims = decode_claims(config, refresh_token, TokenType::Refresh)?;
    let user_id = parse_user_id(&claims)?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let stored = jwt_refresh_tokens::Entity::find()
        .filter(jwt_refresh_tokens::Column::JtiHash.eq(hash_jti(&claims.jti)))
        .filter(jwt_refresh_tokens::Column::RevokedAt.is_null())
        .filter(jwt_refresh_tokens::Column::ExpiresAt.gt(now))
        .one(&txn)
        .await?
        .ok_or(AuthError::InvalidToken)?;

    if stored.user_id != user_id {
        return Err(AuthError::InvalidToken);
    }
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(&txn)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    let role = parse_system_role(&user.system_role)?;

    let mut revoked: jwt_refresh_tokens::ActiveModel = stored.into();
    revoked.revoked_at = Set(Some(now));
    revoked.update(&txn).await?;

    let session = issue_session(&txn, config, &user, role, false).await?;
    txn.commit().await?;
    Ok(session)
}

/// 给「已经是本人」的调用方直接签一份浏览器会话 —— 助手内置浏览器免登录走这条
/// （`/auth/agent-exchange` 用一次性票据换会话）。
///
/// ⚠️ 不复用 `login`：那条要账号密码。`update_login` 传 `false` —— 这不算一次登录，
///    是助手替你打开一页；写 `last_login_at` 会把真实的最后登录时间冲掉。
pub async fn session_for_user(db: &DatabaseConnection, config: &Config, user_id: Uuid) -> Result<AuthSession, AuthError> {
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    let role = parse_system_role(&user.system_role)?;
    let txn = db.begin().await?;
    let session = issue_session(&txn, config, &user, role, false).await?;
    txn.commit().await?;
    Ok(session)
}

pub async fn logout(db: &DatabaseConnection, config: &Config, refresh_token: &str) -> Result<(), AuthError> {
    let claims = decode_claims(config, refresh_token, TokenType::Refresh)?;
    let mut token = jwt_refresh_tokens::Entity::find()
        .filter(jwt_refresh_tokens::Column::JtiHash.eq(hash_jti(&claims.jti)))
        .filter(jwt_refresh_tokens::Column::RevokedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InvalidToken)?;
    token.revoked_at = Some(Utc::now());
    let model: jwt_refresh_tokens::ActiveModel = token.into();
    model.update(db).await?;
    Ok(())
}

pub async fn me(db: &DatabaseConnection, user_id: Uuid) -> Result<MeResponse, AuthError> {
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    me_from_model(user)
}

/// 本人维护的基础资料:姓名与邮箱。账号、角色等仍由管理员在用户管理中调整。
pub async fn update_profile(db: &DatabaseConnection, current_user: &CurrentUser, request: UpdateProfileRequest) -> Result<MeResponse, AuthError> {
    let user_id = current_user.user_id;
    let user_model = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    let display_name = normalize_display_name(&request.display_name)?;
    let email = normalize_email(request.email.as_deref())?;
    if user_model.display_name == display_name && user_model.email == email {
        return me_from_model(user_model);
    }
    let now = Utc::now();
    let mut active: users::ActiveModel = user_model.into();
    active.display_name = Set(display_name.clone());
    active.email = Set(email.clone());
    active.updated_at = Set(now);
    let updated = active.update(db).await.map_err(map_unique_email)?;
    crate::modules::audit::writer::insert(
        db,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "users",
            action: "self_update".to_owned(),
            project_id: None,
            task_id: None,
            target_type: "user".to_owned(),
            target_id: Some(current_user.user_id),
            summary: "更新个人资料".to_owned(),
            diff: Some(serde_json::json!({
                "display_name": display_name,
                "email": email,
            })),
            snapshot: None,
            output_snapshot: serde_json::to_value(&updated).ok(),
            result: None,
        },
    )
    .await?;
    me_from_model(updated)
}

fn me_from_model(user: users::Model) -> Result<MeResponse, AuthError> {
    Ok(MeResponse {
        id: user.id,
        account: user.account,
        display_name: user.display_name,
        email: user.email,
        system_role: parse_system_role(&user.system_role)?,
        must_change_password: user.must_change_password,
        onboarded_at: user.onboarded_at,
        onboarding_state: user.onboarding_state,
        #[cfg(feature = "demo")]
        demo_mode: false, // handler 层会从 state.config 覆盖
    })
}

/// 新手引导完成打点:只在首次(字段为空)时写入当前时间,重复调用幂等返回现值。
pub async fn complete_onboarding(db: &DatabaseConnection, user_id: Uuid) -> Result<MeResponse, AuthError> {
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    if user.onboarded_at.is_none() {
        let now = Utc::now();
        let mut active: users::ActiveModel = user.into();
        active.onboarded_at = Set(Some(now));
        active.updated_at = Set(now);
        active.update(db).await?;
    }
    me(db, user_id).await
}

#[derive(Debug, Deserialize)]
pub struct UpdateOnboardingRequest {
    /// 要浅合并进 onboarding_state 的顶层键;值为 null 表示删除该键。
    pub state: serde_json::Map<String, serde_json::Value>,
}

/// 引导进度写入:浅合并顶层键(null 删键),避免前端为每个引导组件各开一个端点。
/// 体量限制 8KB,防止该字段被当成任意存储用。
pub async fn update_onboarding_state(db: &DatabaseConnection, user_id: Uuid, request: UpdateOnboardingRequest) -> Result<MeResponse, AuthError> {
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    let mut state = user.onboarding_state.as_object().cloned().unwrap_or_default();
    for (key, value) in request.state {
        if value.is_null() {
            state.remove(&key);
        } else {
            state.insert(key, value);
        }
    }
    let merged = serde_json::Value::Object(state);
    if serde_json::to_string(&merged).map(|s| s.len()).unwrap_or(0) > 8 * 1024 {
        return Err(AuthError::InvalidInput("引导状态内容过大".to_owned()));
    }
    let mut active: users::ActiveModel = user.into();
    active.onboarding_state = Set(merged);
    active.updated_at = Set(Utc::now());
    active.update(db).await?;
    me(db, user_id).await
}

/// 重播引导:清空进度状态并把完成时间置回 NULL,前端各引导组件据此重新出现。
pub async fn reset_onboarding(db: &DatabaseConnection, user_id: Uuid) -> Result<MeResponse, AuthError> {
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    let now = Utc::now();
    let mut active: users::ActiveModel = user.into();
    active.onboarding_state = Set(serde_json::json!({}));
    active.onboarded_at = Set(None);
    active.updated_at = Set(now);
    active.update(db).await?;
    me(db, user_id).await
}

fn normalize_display_name(raw: &str) -> Result<String, AuthError> {
    let display_name = raw.trim().to_owned();
    if display_name.is_empty() || display_name.chars().count() > 80 {
        return Err(AuthError::InvalidInput("姓名不能为空且不超过 80 个字符".to_owned()));
    }
    Ok(display_name)
}

/// 邮箱可选:传 None 或空白视为清除;填写时做格式校验并要求全局唯一。
fn normalize_email(raw: Option<&str>) -> Result<Option<String>, AuthError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let email = raw.trim().to_owned();
    if email.is_empty() {
        return Ok(None);
    }
    let valid = email.chars().count() <= 254 && !email.chars().any(char::is_whitespace) && email.matches('@').count() == 1 && {
        let (local, domain) = email.split_once('@').unwrap_or(("", ""));
        !local.is_empty() && local.chars().count() <= 64 && domain.matches('.').count() >= 1 && !domain.starts_with('.') && !domain.ends_with('.') && !domain.contains("..")
    };
    if !valid {
        return Err(AuthError::InvalidInput("邮箱格式不正确".to_owned()));
    }
    Ok(Some(email))
}

fn map_unique_email(error: sea_orm::DbErr) -> AuthError {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("email") || text.contains("users_email_key") {
        AuthError::EmailAlreadyUsed
    } else {
        AuthError::Database(error)
    }
}

pub async fn change_password(db: &DatabaseConnection, user_id: Uuid, current_password: &str, new_password: &str) -> Result<(), AuthError> {
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuthError::InactiveUser)?;
    if !verify_password(current_password, &user.password_hash) {
        return Err(AuthError::InvalidCredentials);
    }
    let password_hash = hash_password(new_password)?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let mut active: users::ActiveModel = user.into();
    active.password_hash = Set(password_hash);
    // 本人改密成功即摘下首登标记;当前 access token 里的标记随 TTL 自然过期,
    // refresh token 已在下面全部吊销,前端会跳回登录页用新密码换干净会话。
    active.must_change_password = Set(false);
    active.updated_at = Set(now);
    active.update(&txn).await?;

    let tokens = jwt_refresh_tokens::Entity::find()
        .filter(jwt_refresh_tokens::Column::UserId.eq(user_id))
        .filter(jwt_refresh_tokens::Column::RevokedAt.is_null())
        .all(&txn)
        .await?;
    for token in tokens {
        let mut active: jwt_refresh_tokens::ActiveModel = token.into();
        active.revoked_at = Set(Some(now));
        active.update(&txn).await?;
    }
    txn.commit().await?;
    Ok(())
}

pub fn decode_access_claims(config: &Config, token: &str) -> Result<JwtClaims, AuthError> {
    decode_claims(config, token, TokenType::Access)
}

fn decode_claims(config: &Config, token: &str, expected_type: TokenType) -> Result<JwtClaims, AuthError> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.set_issuer(std::slice::from_ref(&config.jwt_issuer));
    let claims = decode::<JwtClaims>(token, &DecodingKey::from_secret(config.jwt_secret.as_bytes()), &validation)?.claims;
    if claims.token_type != expected_type {
        return Err(AuthError::InvalidToken);
    }
    Ok(claims)
}

/// 签发登录会话（access + refresh）。pub(crate)：邀请链接注册成功后
/// 直接复用它给新账号发会话（modules/invites/service.rs），与登录同一条签发路径。
pub(crate) async fn issue_session<C: ConnectionTrait + Send + Sync>(conn: &C, config: &Config, user: &users::Model, role: SystemRole, update_login: bool) -> Result<AuthSession, AuthError> {
    let now = Utc::now();
    let access_jti = Uuid::now_v7().to_string();
    let refresh_jti = Uuid::now_v7().to_string();
    let access_exp = now + Duration::seconds(config.access_token_ttl_seconds as i64);
    let refresh_exp = now + Duration::seconds(config.refresh_token_ttl_seconds as i64);
    let access_token = encode_claims(config, &user.id, &user.account, role, user.must_change_password, TokenType::Access, &access_jti, access_exp)?;
    let refresh_token = encode_claims(config, &user.id, &user.account, role, user.must_change_password, TokenType::Refresh, &refresh_jti, refresh_exp)?;

    jwt_refresh_tokens::ActiveModel {
        id: Set(Uuid::now_v7()),
        user_id: Set(user.id),
        jti_hash: Set(hash_jti(&refresh_jti)),
        issued_at: Set(now),
        expires_at: Set(refresh_exp),
        revoked_at: Set(None),
    }
    .insert(conn)
    .await?;

    if update_login {
        let mut active: users::ActiveModel = user.clone().into();
        active.last_login_at = Set(Some(now));
        active.updated_at = Set(now);
        active.update(conn).await?;
    }

    Ok(AuthSession {
        access_token,
        refresh_token,
        token_type: "Bearer",
        expires_in: config.access_token_ttl_seconds,
    })
}

fn encode_claims(
    config: &Config,
    user_id: &Uuid,
    account: &str,
    role: SystemRole,
    must_change_password: bool,
    token_type: TokenType,
    jti: &str,
    expires_at: chrono::DateTime<Utc>,
) -> Result<String, AuthError> {
    let claims = JwtClaims {
        sub: user_id.to_string(),
        account: account.to_owned(),
        system_role: role,
        token_type,
        must_change_password,
        iss: config.jwt_issuer.clone(),
        iat: Utc::now().timestamp() as usize,
        exp: expires_at.timestamp() as usize,
        jti: jti.to_owned(),
    };
    Ok(encode(&Header::new(Algorithm::HS256), &claims, &EncodingKey::from_secret(config.jwt_secret.as_bytes()))?)
}

fn parse_user_id(claims: &JwtClaims) -> Result<Uuid, AuthError> {
    Uuid::parse_str(&claims.sub).map_err(|_| AuthError::InvalidToken)
}

fn parse_system_role(value: &str) -> Result<SystemRole, AuthError> {
    match value {
        "super_admin" => Ok(SystemRole::SuperAdmin),
        "user" => Ok(SystemRole::User),
        _ => Err(AuthError::InvalidSystemRole),
    }
}

fn hash_jti(jti: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(jti.as_bytes());
    crate::common::hex_encode(&hasher.finalize())
}
