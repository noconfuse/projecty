#[cfg(feature = "demo")]
use crate::http::middleware::demo_guard;
use crate::{
    config,
    http::middleware::{access_log, agent_audit_capture, kill_switch_check, security_headers},
    http::routes::api_router,
    state::AppState,
};
use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware::{from_fn, from_fn_with_state},
};
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
};

/// 预渲染页面（`/landing`、`/manual/overview` …）在磁盘上是 `landing.html` /
/// `manual/overview.html` —— 这是 SvelteKit 的产物命名规则，而 `ServeDir` **不会**把
/// `/landing` 映射到 `landing.html`（它只认同名文件，或目录下的 `index.html`）。
/// 不补这一层的话，预渲染出来的真 HTML 根本命中不了，访客与爬虫拿到的还是
/// `index.html` 那个空壳 —— SEO 等于白做。
///
/// 做法：进入静态托管**之前**，对「不带扩展名、且不是 `/api` 前缀」的路径，试一次
/// `<static_dir>/<path>.html` 是否存在；存在就把请求路径改写成 `.html`。
/// 找不到则原样放行 —— 仍由 `index.html` 兜底，产品本体的 SPA 路由行为不变。
///
/// ⚠️ 每次只多一次 `is_file()` 检查，且 `/api/*` 与带扩展名的路径直接短路。
async fn prerendered_html_rewrite(axum::extract::State(state): axum::extract::State<AppState>, mut req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    let path = req.uri().path().to_owned();
    if !path.starts_with("/api/") && path != "/" && !path.contains('.') {
        let candidate = std::path::Path::new(&state.config.static_dir).join(format!("{}.html", path.trim_start_matches('/')));
        if candidate.is_file() {
            let mut parts = req.uri().clone().into_parts();
            if let Ok(pq) = format!("{path}.html").parse() {
                parts.path_and_query = Some(pq);
                if let Ok(uri) = axum::http::Uri::from_parts(parts) {
                    *req.uri_mut() = uri;
                }
            }
        }
    }
    next.run(req).await
}

pub fn build_router(state: AppState) -> Router {
    let static_dir = state.config.static_dir.clone();

    // 静态托管的 `.html` 改写要用到 state，但 `with_state(state)` 会把 state move 走 ⇒ 先克隆。
    let rewrite_state = state.clone();

    // Demo 模式守卫:编译期 feature gate,默认用户构建不含此层。
    // 放在 kill_switch_check 内层,被 demo_guard 挡掉的请求也被 CORS 覆盖。
    #[cfg(feature = "demo")]
    let router = api_router().layer(from_fn_with_state(state.clone(), demo_guard));
    #[cfg(not(feature = "demo"))]
    let router = api_router();

    router
        // Kill Switch 紧急切断,和 503 一起被 CORS 覆盖。
        .layer(from_fn_with_state(state.clone(), kill_switch_check))
        // axum 默认 2MB 上限会挡住上传,放宽到附件总上限加少量表单开销
        //(分片上传另有限制:单个分片请求体由路由级 DefaultBodyLimit 约束在 chunk 大小)。
        .layer(DefaultBodyLimit::max(config::UPLOAD_MAX_BYTES + 65_536))
        .layer(CorsLayer::permissive())
        // 最外层访问日志:2xx 一行 INFO,4xx/5xx 带响应体与耗时,替代默认等级下不输出的 TraceLayer。
        // 放在门禁外层,被挡的写请求才会留下日志(用户报「突然不能用了」时能查到具体接口)。
        .layer(from_fn(access_log))
        // Agent 审计上下文注入:只对 X-Request-Source: mcp/openapi 请求生效,零 DB 操作。
        .layer(from_fn(agent_audit_capture))
        .with_state(state)
        // 前端纯 SPA 静态托管:未命中 /healthz 与 /api/v1 的路径全部落到静态文件;
        // 目录内找不到的走 fallback 回 index.html 且带 200 状态码
        //(not_found_service 会保留 404,深链接刷新会拿到 404 页语义),
        // 由前端路由接管。静态路由挂在访问日志层之外,避免每个 _app 资产刷一行 INFO。
        .fallback_service(ServeDir::new(&static_dir).fallback(ServeFile::new(static_dir.join("index.html"))))
        // ⚠️ 必须放在 `fallback_service` **之后**：axum 的 `layer` 只作用于「已经注册的」
        //    路由与 fallback（官方文档：先加路由/fallback，再 layer）。放前面的话它管不到
        //    静态兜底，预渲染页面照样命中不了。
        .layer(from_fn_with_state(rewrite_state, prerendered_html_rewrite))
        // 安全响应头：放在静态兜底与门禁之外，API / 静态资产 / 404 一律带上。
        // 不放最外层是为了让 request_id 仍是最外层，保持其 request-local 作用域。
        .layer(from_fn(security_headers))
        // 请求 ID：放在**最外层**，这样访问日志、门禁拒绝、静态兜底与 handler 全在同一个
        // 作用域里，日志和响应信封（meta.request_id）指的是同一个值。
        .layer(from_fn(crate::http::request_id::attach))
}
