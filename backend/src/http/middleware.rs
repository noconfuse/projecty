//! HTTP 层基础中间件说明。
//!
//! 当前 JWT 身份解析由 `CurrentUser` extractor 完成,
//! CORS 在应用路由中统一配置。

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{
        Method,
        header::{CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue, X_CONTENT_TYPE_OPTIONS},
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::RwLock;

#[cfg(feature = "demo")]
use crate::http::error::AppError;
use crate::http::extractors::AgentAuditContext;
use crate::state::AppState;

/// 错误响应体最多读取的字节数:错误 envelope / rejection 文本都很小,
/// 超过说明不是可读文本,放弃记录(请求体本身不受影响,不会去碰附件下载流)。
const ERROR_BODY_LOG_LIMIT: usize = 4096;
/// 日志里展示的响应体长度上限,截断避免刷屏。
const ERROR_BODY_DISPLAY_CHARS: usize = 300;

/// Agent 审计拦截器最多读取的 request body 字节数 (JSON 入参,通常几十 KB)。
const AGENT_AUDIT_BODY_LIMIT: usize = 1024 * 1024; // 1MB

/// 访问日志:每个请求一行 INFO(方法/路径/状态/耗时),
/// 4xx/5xx 额外带响应体与请求 Content-Length——参数反序列化失败、
/// 请求体超限这类被 axum 拒绝的请求在默认日志级别下就能看到原因。
pub async fn access_log(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let content_length = request.headers().get(CONTENT_LENGTH).and_then(|value| value.to_str().ok()).map(str::to_owned);
    let started = std::time::Instant::now();

    let response = next.run(request).await;
    let status = response.status();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    // 与响应信封里的 meta.request_id 同一个值（request_id 中间件在最外层建立作用域）。
    let request_id = crate::http::request_id::current().unwrap_or_default();

    if status.is_success() || status.is_redirection() {
        tracing::info!(%method, %uri, status = status.as_u16(), elapsed_ms, %request_id, "request completed");
        return response;
    }

    // 读出错误响应体记日志后原样放回;失败的都是小 JSON/纯文本,
    // 成功响应(含附件 206 分段流)在上面提前返回,不会被缓冲。
    let (mut parts, body) = response.into_parts();
    let logged = to_bytes(body, ERROR_BODY_LOG_LIMIT).await.ok();
    if logged.is_none() {
        // 读不回来就不能保留旧 Content-Length,否则响应长度对不上会挂起客户端。
        parts.headers.remove(CONTENT_LENGTH);
    }
    let body_text = logged.as_ref().map(|bytes| String::from_utf8_lossy(bytes).chars().take(ERROR_BODY_DISPLAY_CHARS).collect::<String>());
    let response = Response::from_parts(parts, Body::from(logged.unwrap_or_default()));

    if status.is_server_error() {
        tracing::error!(
            %method, %uri, status = status.as_u16(), elapsed_ms, %request_id,
            body = body_text.as_deref().unwrap_or("<unreadable>"),
            "request failed"
        );
    } else {
        tracing::warn!(
            %method, %uri, status = status.as_u16(), elapsed_ms, %request_id,
            content_length = content_length.as_deref().unwrap_or(""),
            body = body_text.as_deref().unwrap_or("<unreadable>"),
            "request rejected"
        );
    }
    response
}

/// Agent / OpenAPI 调用审计上下文注入。
///
/// 只对带 `X-Request-Source: mcp` / `openapi` header 的请求生效;
/// 人类浏览器请求(没有该 header)直接 next.run(),零额外开销。
///
/// 工作方式(middleware 不做任何 DB 操作):
///   检测到 X-Request-Source header
///   → 读 request body 为 JSON (handler 写 operation_logs.input_snapshot 用)
///   → 读 X-MCP-Agent-Info header 为 JSON (handler 写 agent_info 用)
///   → request.extensions_mut().insert(AgentAuditContext { ... })
///   → next.run(request)
///
/// handler 通过 CurrentUser.audit_ctx 拿到这两个值,一次 INSERT 写完所有审计字段,
/// 和业务事务同生共死。
pub async fn agent_audit_capture(request: Request, next: Next) -> Response {
    let source = request.headers().get("x-request-source").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let is_agent = source == "mcp" || source == "openapi";
    if !is_agent {
        return next.run(request).await;
    }

    // 在消费 request 之前把 X-MCP-Agent-Info header 的值 clone 出来
    let agent_info_header = request.headers().get("x-mcp-agent-info").and_then(|v| v.to_str().ok()).map(|s| s.to_owned());

    // 只对「JSON 且确定不超上限」的 body 做审计快照; 其余 (二进制分片 / 超大 / 未知长度)
    // 必须原样透传 —— to_bytes 超限会返回 Err, 若仍用读回的字节重组请求, body 就被换成空,
    // handler 收到的 Content-Length 与实际不符 (MCP 附件上传 >1MB 分片必现 400 的元凶)。
    let is_json = request.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json"));
    let small_enough = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n <= AGENT_AUDIT_BODY_LIMIT);
    if !is_json || !small_enough {
        let (mut parts, body) = request.into_parts();
        let agent_info: Option<Value> = agent_info_header.and_then(|s| serde_json::from_str(&s).ok());
        parts.extensions.insert(AgentAuditContext { input_snapshot: None, agent_info });
        return next.run(Request::from_parts(parts, body)).await;
    }

    // 读 request body
    let (mut parts, body) = request.into_parts();
    let request_body_bytes = to_bytes(body, AGENT_AUDIT_BODY_LIMIT).await.unwrap_or_default();
    let input_snapshot: Option<Value> = serde_json::from_slice(&request_body_bytes).ok();

    // 读 X-MCP-Agent-Info header
    let agent_info: Option<Value> = agent_info_header.and_then(|s| serde_json::from_str(&s).ok());

    // 注入 AgentAuditContext 到 extensions
    parts.extensions.insert(AgentAuditContext { input_snapshot, agent_info });

    tracing::info!(source, path = %parts.uri.path(), "agent_audit: context injected");

    let request = Request::from_parts(parts, Body::from(request_body_bytes));
    next.run(request).await
}

#[cfg(test)]
mod audit_capture_tests {
    use super::{AGENT_AUDIT_BODY_LIMIT, agent_audit_capture};
    use axum::{
        Router,
        body::{Body, to_bytes},
        extract::Request,
        http::header::{CONTENT_TYPE, HeaderValue},
        middleware::from_fn,
        routing::put,
    };
    use tower::ServiceExt;

    /// 回显实际收到的 body 长度 —— 中间件若把 body 换空,这里就露馅。
    async fn echo_body_len(req: Request) -> String {
        let bytes = to_bytes(req.into_body(), usize::MAX).await.unwrap();
        format!("len={}", bytes.len())
    }

    fn mcp_put(uri: &str, content_type: &'static str, body: Vec<u8>) -> Request {
        let mut req = Request::builder()
            .method("PUT")
            .uri(uri)
            .header("x-request-source", "mcp")
            .header(CONTENT_TYPE, HeaderValue::from_static(content_type))
            .body(Body::from(body))
            .unwrap();
        req.headers_mut().insert("x-mcp-agent-info", HeaderValue::from_static(r#"{"name":"test"}"#));
        req
    }

    /// 回归: >1MB 的二进制 body (附件分片) 必须原样透传。
    /// 旧实现 to_bytes 超限失败后用空字节重组请求, handler 收到空 body → 分片上传必 400。
    #[tokio::test]
    async fn oversized_binary_body_passes_through_untouched() {
        let app = Router::new().route("/chunks/0", put(echo_body_len)).layer(from_fn(agent_audit_capture));
        let big = vec![7u8; AGENT_AUDIT_BODY_LIMIT + 1];
        let expected = format!("len={}", big.len());
        let resp = app.oneshot(mcp_put("/chunks/0", "application/octet-stream", big)).await.unwrap();
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body.as_ref(), expected.as_bytes());
    }

    /// 小 JSON body 仍走审计快照路径, handler 收到完整内容。
    #[tokio::test]
    async fn small_json_body_still_reaches_handler() {
        let app = Router::new().route("/x", put(echo_body_len)).layer(from_fn(agent_audit_capture));
        let json = br#"{"a":1}"#.to_vec();
        let expected = format!("len={}", json.len());
        let resp = app.oneshot(mcp_put("/x", "application/json", json)).await.unwrap();
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body.as_ref(), expected.as_bytes());
    }
}

/// Kill Switch: 全局紧急切断保险丝。
/// 激活后所有写请求 (POST/PATCH/DELETE/PUT) 返回 503,读请求不受影响。
/// 内存缓存 (Arc<RwLock<bool>>), 零 DB 操作。
///
/// 豁免路径 (恢复通道):
/// - kill-switch 开关本身: 挡掉它, 激活后管理员就再也没法通过 API 关闭 (自锁)。
/// - 登录/续期: 切断期间超管 token 过期, 就永远登不进来关闭了。
pub async fn kill_switch_check(state: axum::extract::State<AppState>, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let is_write = matches!(method, Method::POST | Method::PATCH | Method::DELETE | Method::PUT);

    if !is_write {
        return next.run(request).await;
    }

    let path = request.uri().path();
    if path == "/api/v1/admin/kill-switch"
        || matches!(
            path,
            // 登录通道：切断期间 token 过期就再也进不来了。助手内置浏览器的
            // 「换票 → 换会话」等价于登录，同样放行（进来只能看，写照样 503）。
            "/api/v1/auth/login" | "/api/v1/auth/refresh" | "/api/v1/auth/logout" | "/api/v1/auth/agent-ticket" | "/api/v1/auth/agent-exchange"
        )
    {
        return next.run(request).await;
    }

    let active = *state.kill_switch.read().await;
    if !active {
        return next.run(request).await;
    }

    tracing::warn!(
        %method,
        path = %request.uri().path(),
        "write request blocked: kill switch active"
    );

    let body = serde_json::json!({
        "error": "kill_switch_active",
        "message": "系统紧急切断中,所有写操作已暂停。请联系管理员。"
    });
    (axum::http::StatusCode::SERVICE_UNAVAILABLE, axum::Json(body)).into_response()
}

// RwLock 未使用警告抑制 (在 AppState 里用到)
#[allow(dead_code)]
fn _rwlock_in_use(_: &Arc<RwLock<bool>>) {}

/// Demo 模式守卫:编译期 feature gate,仅在 `--features demo` 时存在。
///
/// Demo 模式**只拦截一类操作**:
/// - /api/v1/admin/kill-switch       — 系统紧急切断,demo 用户不该碰
///
/// 以下**不拦**(产品核心功能,demo 就是让用户体验这些):
/// - 用户 CRUD / 导入 / 模板     —— 员工管理
/// - API Key CRUD                —— MCP 集成
/// - Webhook / Invites / 自定义字段 / 流转规则
///
/// 用户构建(feature 默认关闭)完全不含此函数。
#[cfg(feature = "demo")]
pub async fn demo_guard(state: axum::extract::State<AppState>, request: Request, next: Next) -> Response {
    if !state.config.demo_mode {
        return next.run(request).await;
    }

    if is_demo_blocked(request.uri().path(), request.method()) {
        tracing::warn!(
            method = %request.method(),
            path = request.uri().path(),
            "demo guard blocked request"
        );
        return AppError::forbidden("Demo 模式下此操作不可用").into_response();
    }

    next.run(request).await
}

#[cfg(feature = "demo")]
fn is_demo_blocked(path: &str, method: &Method) -> bool {
    let _ = method;
    // /api/v1/admin/kill-switch — 全部拦截(系统紧急切断)
    path == "/api/v1/admin/kill-switch"
}

/// 允许嵌本页（iframe）的 origin 白名单。
///
/// - `'self'`：网页端自身的附件预览 `iframe src=blob:` 走同源，不能把自己挡了；
/// - `http://127.0.0.1:*`：朴捷助手桌面端。tao+wry 把界面当本地网页加载
///   （`agentd/src/main.rs` 的 `http://{127.0.0.1:<port>}/`，端口 7861 被占会退随机端口），
///   右栏内置浏览器再用 iframe 嵌本网页端 —— 父文档 origin 就是本机这个可变端口。
///   用 `*` 通配端口而非写死 7861，正是为了不被退端口的情况打断。
///
/// 只放行本机回路地址：既能挡外部站点点击劫持，又不给「恶意网站把网页端套进去」留口子。
/// IPv6 回环 `::1` 不在内（agentd 只 bind 127.0.0.1，见 `ui.rs::bind` 的 Ipv4Addr::LOCALHOST）。
/// 唯一的残留面是「本机任意进程用 127.0.0.1 起页面来嵌」——能在本机起服务已是本机失陷，
/// 不属于点击劫持的威胁模型。
const FRAME_ANCESTORS: &str = "frame-ancestors 'self' http://127.0.0.1:*";

/// 全站安全响应头，挂在 router 最外层：API、静态资产、预渲染页与 404 兜底全覆盖。
///
/// 这里只放对所有响应都成立、且与页面内容无关的头。`frame-ancestors` 必须走响应头
/// （CSP meta 不支持该指令）；其余 CSP 指令仍由前端构建期的 `<meta http-equiv>` 负责
/// （SvelteKit `kit.csp.mode='hash'` 为内联脚本算 sha256，见 frontend/svelte.config.js）。
/// 两份 CSP 没有指令重叠，不会取交集把内联脚本拦掉。
pub async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert("referrer-policy", HeaderValue::from_static("strict-origin-when-cross-origin"));
    // 用 entry 而非 insert：端点若已自行声明 CSP，不覆盖它（frame-ancestors 由该端点负责）。
    headers
        .entry(CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(FRAME_ANCESTORS));
    response
}

#[cfg(test)]
mod security_headers_tests {
    use super::{FRAME_ANCESTORS, security_headers};
    use axum::{Router, body::Body, http::{Request, StatusCode}, middleware::from_fn, routing::get};
    use tower::ServiceExt;

    #[tokio::test]
    async fn headers_present_on_both_success_and_error() {
        let app = Router::new()
            .route("/ok", get(|| async { "ok" }))
            .route("/bad", get(|| async { StatusCode::BAD_REQUEST }))
            .layer(from_fn(security_headers));

        for (uri, expected) in [("/ok", StatusCode::OK), ("/bad", StatusCode::BAD_REQUEST)] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), expected);
            assert_eq!(resp.headers().get("x-content-type-options").unwrap(), "nosniff");
            assert_eq!(resp.headers().get("referrer-policy").unwrap(), "strict-origin-when-cross-origin");
            assert_eq!(resp.headers().get("content-security-policy").unwrap(), FRAME_ANCESTORS);
        }
    }

    #[test]
    fn frame_ancestors_allowlist_is_exact() {
        // 白名单写错一个字就是两种事故：放太宽（外部点击劫持）/ 放太窄（桌面端 iframe 白屏）。
        let csp = FRAME_ANCESTORS;
        assert!(csp.starts_with("frame-ancestors "));
        assert!(csp.contains("'self'"), "网页端自己的 blob iframe 要放行");
        assert!(csp.contains("http://127.0.0.1:*"), "桌面端本地可变端口要放行");
        assert!(!csp.contains('*') || csp.contains("127.0.0.1:*"), "除本机端口外不得有裸通配符");
        assert!(!csp.contains("https:"), "桌面端 UI 只走 http 回环，不放 https");
        assert!(!csp.contains("localhost"), "agentd 用 127.0.0.1 字面量，放行 localhost 等于放外部可解析域名");
    }

    #[tokio::test]
    async fn does_not_overwrite_existing_content_security_policy() {
        // 端点自己声明的 CSP（如未来的附件内联策略）不能被本中间件冲掉。
        let app = Router::new()
            .route("/", get(|| async {
                (
                    [(axum::http::header::CONTENT_SECURITY_POLICY, axum::http::HeaderValue::from_static("default-src 'none'"))],
                    "ok",
                )
            }))
            .layer(from_fn(security_headers));

        let resp = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.headers().get("content-security-policy").unwrap(), "default-src 'none'");
        assert_eq!(resp.headers().get("x-content-type-options").unwrap(), "nosniff");
    }
}
