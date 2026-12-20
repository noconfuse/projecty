use axum::{
    extract::FromRequestParts,
    http::{header::AUTHORIZATION, header::HeaderName, request::Parts},
};
use serde_json::Value;
use std::future::Future;
use uuid::Uuid;

use crate::domain::permissions::SystemRole;
use crate::{http::error::AppError, modules::auth::service::decode_access_claims, state::AppState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserType {
    Human,
    Ai,
}

impl UserType {
    pub fn from_str(s: &str) -> Self {
        match s {
            "ai" => UserType::Ai,
            _ => UserType::Human,
        }
    }
}

/// 调用入口: 让审计日志一眼区分"浏览器点的 vs MCP 调的 vs 通用 API Key"
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestSource {
    Web,
    Mcp,
    OpenApi,
    System,
}

impl RequestSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Mcp => "mcp",
            Self::OpenApi => "openapi",
            Self::System => "system",
        }
    }

    /// API Key 认证的来源派生：只允许区分 mcp/openapi，
    /// 其余值（含伪造的 web/system）一律归 OpenApi — 来源由认证方式决定，不信任 header 自报
    fn from_api_key_header(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()) {
            Some(v) if v == "mcp" => Self::Mcp,
            _ => Self::OpenApi,
        }
    }
}

/// middleware 注入到 request extensions 的 HTTP 层审计上下文 —
/// handler 通过 CurrentUser.audit_ctx 拿这些值, 一次写完所有审计字段。
#[derive(Debug, Clone, Default)]
pub struct AgentAuditContext {
    /// 请求 body 解析后的 JSON (handler 用来写 operation_logs.input_snapshot)
    pub input_snapshot: Option<Value>,
    /// 从 X-MCP-Agent-Info header 解析的 Agent 身份 (handler 用来写 agent_info)
    pub agent_info: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub user_id: Uuid,
    /// 「在建设计」：账号 / 用户类型属于人机身份识别，目前尚无消费方。
    /// 这里用**局部** `allow(dead_code)` 而不是 `main.rs` 的 crate 级豁免 ——
    /// crate 级豁免会把全仓死代码一起藏掉（曾经藏了 33 项）。接线后请一并删掉这两行豁免。
    #[allow(dead_code)]
    pub account: String,
    pub system_role: SystemRole,
    #[allow(dead_code)]
    pub user_type: UserType,
    pub api_key_id: Option<Uuid>,
    /// L2：当前 API Key 是否开启「高危变更需审批」（仅 API Key 认证可能为 true，
    /// 交互式会话恒 false —— web 端不走审批闸）。
    pub api_key_require_approval: bool,
    pub request_source: RequestSource,
    /// middleware 注入的 HTTP 层审计上下文 — MCP/openapi 请求时有值, 人类浏览器请求时 None
    pub audit_ctx: Option<AgentAuditContext>,
}

impl CurrentUser {
    pub fn dev_user() -> Self {
        Self {
            user_id: Uuid::nil(),
            account: "dev".to_owned(),
            system_role: SystemRole::SuperAdmin,
            user_type: UserType::Human,
            api_key_id: None,
            api_key_require_approval: false,
            request_source: RequestSource::System,
            audit_ctx: None,
        }
    }
}

fn try_bearer_jwt(parts: &Parts, state: &AppState) -> Option<Result<CurrentUser, AppError>> {
    let header = parts.headers.get(AUTHORIZATION)?.to_str().ok()?;
    let token = header.strip_prefix("Bearer ").or_else(|| header.strip_prefix("bearer "))?.trim();
    if token.is_empty() {
        return None;
    }
    let claims = match decode_access_claims(&state.config, token) {
        Ok(c) => c,
        Err(_) => return Some(Err(AppError::unauthorized("登录凭证无效或已过期"))),
    };
    let user_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return Some(Err(AppError::unauthorized("登录凭证中的用户标识无效"))),
    };
    // 首登强制改密:标记在签发的 claims 里(登录/续期时从 users 表带入),命中的会话
    // 只放行「查本人资料 + 本人改密」两条路径,其余一律 403。
    // 改密成功后 refresh token 全部吊销,用户重新登录即拿到无标记的干净会话。
    if claims.must_change_password && !is_password_change_exempt(request_path(parts)) {
        return Some(Err(AppError::forbidden("需要先修改初始密码")));
    }
    let audit_ctx = parts.extensions.get::<AgentAuditContext>().cloned();
    Some(Ok(CurrentUser {
        user_id,
        account: claims.account,
        system_role: claims.system_role,
        user_type: UserType::Human,
        api_key_id: None,
        api_key_require_approval: false,
        request_source: RequestSource::Web,
        audit_ctx,
    }))
}

async fn try_api_key(parts: &Parts, state: &AppState) -> Option<Result<CurrentUser, AppError>> {
    let key = parts.headers.get("X-API-Key")?.to_str().ok()?.trim().to_owned();
    if key.is_empty() {
        return None;
    }
    let auth = match crate::modules::auth::api_keys_service::verify_api_key(&state.db, &key).await {
        Ok(a) => a,
        Err(e) => {
            return Some(Err(match e {
                crate::modules::auth::api_keys_service::ApiKeyError::NotFound | crate::modules::auth::api_keys_service::ApiKeyError::Expired => AppError::unauthorized("API Key 无效或已失效"),
                crate::modules::auth::api_keys_service::ApiKeyError::InactiveUser => AppError::unauthorized("账户已停用"),
                crate::modules::auth::api_keys_service::ApiKeyError::Database(_) => AppError::internal("认证服务暂时不可用"),
                _ => AppError::unauthorized("认证失败"),
            }));
        }
    };
    // key_id 与 L2 审批开关由 verify_api_key 一次查回，不再按 prefix 二次查 api_keys。
    let user = auth.user;
    let system_role = match user.system_role.as_str() {
        "super_admin" => SystemRole::SuperAdmin,
        _ => SystemRole::User,
    };

    let user_type = UserType::from_str(&user.user_type);

    // 来源由认证方式派生：API Key 只区分 mcp/openapi，伪造 web/system 无效
    let request_source = RequestSource::from_api_key_header(parts.headers.get(HeaderName::from_static("x-request-source")).and_then(|v| v.to_str().ok()));

    let audit_ctx = parts.extensions.get::<AgentAuditContext>().cloned();

    Some(Ok(CurrentUser {
        user_id: user.id,
        account: user.account,
        system_role,
        user_type,
        api_key_id: Some(auth.key_id),
        api_key_require_approval: auth.require_approval_for_high_risk,
        request_source,
        audit_ctx,
    }))
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;

    fn from_request_parts(parts: &mut Parts, state: &AppState) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let state = state.clone();
        let headers_present = parts.headers.contains_key(AUTHORIZATION) || parts.headers.contains_key("X-API-Key");
        async move {
            if let Some(result) = try_bearer_jwt(parts, &state) {
                return result;
            }
            if let Some(result) = try_api_key(parts, &state).await {
                return result;
            }
            if headers_present {
                Err(AppError::unauthorized("提供的认证凭证无效或已过期"))
            } else {
                Err(AppError::unauthorized("需要 Bearer Token 或 X-API-Key"))
            }
        }
    }
}

/// 仅交互式会话（Bearer JWT）可用的身份 — 身份治理端点（api-keys 管理 / 改密码 / 用户管理）专用。
/// 设计原则：身份治理能力不放给 API Key（不放，而非堵），API Key 认证的请求天然到不了这些端点。
#[derive(Debug, Clone)]
pub struct SessionUser(pub CurrentUser);

impl std::ops::Deref for SessionUser {
    type Target = CurrentUser;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FromRequestParts<AppState> for SessionUser {
    type Rejection = AppError;

    fn from_request_parts(parts: &mut Parts, state: &AppState) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let state = state.clone();
        let has_api_key = parts.headers.contains_key("X-API-Key");
        async move {
            match try_bearer_jwt(parts, &state) {
                Some(result) => result.map(SessionUser),
                None if has_api_key => Err(AppError::forbidden("身份治理操作仅支持浏览器会话登录")),
                None => Err(AppError::unauthorized("需要 Bearer Token")),
            }
        }
    }
}

/// 强制改密期间唯一放行的路径:查本人资料(前端守卫要读标记)与本人改密(唯一的逃生门)。
/// 改密端点本身是 SessionUser 提取器,同样经过 try_bearer_jwt,所以必须在白名单内。
fn is_password_change_exempt(path: &str) -> bool {
    matches!(path, "/api/v1/me" | "/api/v1/me/password")
}

/// 提取器运行在 nest("/api/v1") 内部,parts.uri.path() 已被剥掉前缀(如 /me),
/// 而白名单按完整路径匹配 —— 优先取 nest 写入 extensions 的 OriginalUri,无 nest 时
/// fallback 到 parts.uri.path()。
fn request_path(parts: &Parts) -> &str {
    parts.extensions.get::<axum::extract::OriginalUri>().map(|uri| uri.0.path()).unwrap_or_else(|| parts.uri.path())
}

/// 定义一个「URL 里的短键」类型：反序列化时自动归一化（trim + 转大写）。
///
/// 归一化**只在这里发生一次** —— 路径参数走 `Deserialize`，
/// 查询参数/请求体里的键也调 `<Type>::normalize`，全仓只有一份规则。
///
/// 语义是**查询**而非**校验**：只 trim + 转大写，不校验格式、不报错 ——
/// 格式非法的键查不到自然返回 404，不该是 400。
macro_rules! normalized_url_key {
    ($name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Deserialize)]
        #[serde(from = "String")]
        pub struct $name(String);

        impl $name {
            /// 全仓唯一的归一化实现。
            pub fn normalize(value: &str) -> String {
                value.trim().to_ascii_uppercase()
            }
        }

        /// 反序列化时（路径参数 / 查询参数 / 请求体）自动归一化 —— 这是"入口一处"的落点。
        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(Self::normalize(&value))
            }
        }

        /// 让 `&Self` 在需要 `&str` 的地方自动降级，service 签名不必改动。
        impl std::ops::Deref for $name {
            type Target = str;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

normalized_url_key!(
    ProjectKey,
    "URL 路径里的 `project_key`。项目 Key 在库里以大写存储（创建时经 \
     `projects::service::normalize_project_key` 强转，只允许大写字母/数字/短横线），\
     所以 `/projects/pkv2/...` 与 `/projects/PKV2/...` 指向同一个项目。"
);

normalized_url_key!(
    TaskKey,
    "URL 路径里的 `task_key`。任务 Key 由「项目KEY-序号」拼成（`tasks/service.rs` 的 \
     `format!(\"{}-{}\", project.project_key, task_number)`），同样是库里存大写。"
);

#[cfg(test)]
mod tests {
    use super::{ProjectKey, TaskKey, is_password_change_exempt, request_path};

    /// 白名单只含「查本人 + 改密」两条;身份治理(api-keys)与业务路径一律不放行。
    #[test]
    fn password_change_exempt_paths() {
        assert!(is_password_change_exempt("/api/v1/me"));
        assert!(is_password_change_exempt("/api/v1/me/password"));

        assert!(!is_password_change_exempt("/api/v1/me/api-keys"));
        assert!(!is_password_change_exempt("/api/v1/projects"));
        assert!(!is_password_change_exempt("/api/v1/users"));
    }

    /// nest("/api/v1") 内部 parts.uri 已被剥前缀,白名单判断必须走 OriginalUri 的完整路径,
    /// 否则 /api/v1/me 会被误判成 /me 而 403(真实联调中发现过)。
    #[test]
    fn request_path_prefers_original_uri() {
        let (mut parts, _) = axum::http::Request::builder().uri("/me").body(()).expect("request").into_parts();
        parts.extensions.insert(axum::extract::OriginalUri("/api/v1/me".parse().expect("uri")));
        assert_eq!(request_path(&parts), "/api/v1/me");

        let (parts, _) = axum::http::Request::builder().uri("/api/v1/me").body(()).expect("request").into_parts();
        assert_eq!(request_path(&parts), "/api/v1/me");
    }

    #[test]
    fn normalize_trims_and_uppercases() {
        assert_eq!(ProjectKey::normalize("pkv2"), "PKV2");
        assert_eq!(ProjectKey::normalize("  pkv2  "), "PKV2");
        assert_eq!(ProjectKey::normalize("PkV2"), "PKV2");
        assert_eq!(ProjectKey::normalize("pk-v2"), "PK-V2");

        assert_eq!(TaskKey::normalize("pkv2-7"), "PKV2-7");
        assert_eq!(TaskKey::normalize("  pkv2-7 "), "PKV2-7");
    }

    #[test]
    fn normalize_is_idempotent() {
        let once = ProjectKey::normalize("pkv2");
        assert_eq!(ProjectKey::normalize(&once), once);

        let once = TaskKey::normalize("pkv2-7");
        assert_eq!(TaskKey::normalize(&once), once);
    }

    /// 从路径参数反序列化时就会归一化 —— 这是"入口一处"的关键。
    /// 取值一律走 `Deref<Target = str>`（`&*key`），newtype 本身不再提供 `as_str()`。
    #[test]
    fn deserialize_normalizes() {
        let key: ProjectKey = serde_json::from_str("\"pkv2\"").expect("deserialize");
        assert_eq!(&*key, "PKV2");
        assert_eq!(key.to_string(), "PKV2");

        let key: TaskKey = serde_json::from_str("\"pkv2-7\"").expect("deserialize");
        assert_eq!(&*key, "PKV2-7");
    }

    /// 非法/空键不报错，交给查不到 → 404。
    #[test]
    fn never_rejects() {
        let empty: ProjectKey = serde_json::from_str("\"\"").expect("empty ok");
        assert_eq!(&*empty, "");

        let junk: TaskKey = serde_json::from_str("\"!!\"").expect("junk ok");
        assert_eq!(&*junk, "!!");
    }
}
