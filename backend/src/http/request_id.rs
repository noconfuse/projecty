//! 请求 ID：每个请求一个可追溯的标识，贯穿访问日志、响应头与响应信封的 `meta.request_id`。
//!
//! 为什么用 task-local 而不是 request extension：`success()` / `AppError::into_response`
//! 是被几百个 handler 直接调用的纯函数式 helper，拿不到 `Request`；而 task-local 恰好
//! 只在这一层中间件的作用域内生效，覆盖「handler 执行期间」，无需改任何调用点。
//!
//! 客户端可以自带 `X-Request-ID`（网关 / 重试链路会透传），但只认严格形状 ——
//! 外部字符串直接进日志会被注入换行，也会让「一个 id 撞多个请求」，排障反而更乱。

use axum::{
    extract::Request,
    http::{HeaderName, HeaderValue},
    middleware::Next,
    response::Response,
};
use uuid::Uuid;

/// 同一 id 最多 64 字符，且只允许 URL / 日志都安全的安全字符集。
const MAX_LEN: usize = 64;

pub const HEADER: HeaderName = HeaderName::from_static("x-request-id");

tokio::task_local! {
    static CURRENT: String;
}

/// 当前请求的 id。不在请求作用域内（后台 worker、单元测试直接调 handler）返回 `None`。
pub fn current() -> Option<String> {
    CURRENT.try_with(|value| value.clone()).ok()
}

/// 响应信封用：拿不到就退回占位符，绝不让 `meta` 缺字段（前端会校验它是 string）。
///
/// 注意这个 `"no-request"` **只是信封占位**，出现在没有 HTTP 请求作用域的场景（如直接
/// 调 handler 的单测）。它与审计表 `operation_logs.request_id` 的 `NULL` 语义相同、
/// 表示形式不同：审计写入走 [`current()`]，作用域外落 `NULL`，不是这个字符串。
/// 所以别拿 `"no-request"` 去审计里反查 —— 查不到，正确做法是不带 `request_id` 过滤。
pub fn current_or_placeholder() -> String {
    current().unwrap_or_else(|| "no-request".to_owned())
}

fn usable(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_LEN && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// 给请求挂上 id：优先沿用客户端/网关带来的，否则新生成（v7，按时间有序，方便按日志排序）。
/// 响应头同样回写一个，前端报障时可以只给这一个头。
pub async fn attach(request: Request, next: Next) -> Response {
    let incoming = request.headers().get(HEADER).and_then(|value| value.to_str().ok()).filter(|value| usable(value)).map(str::to_owned);
    let id = incoming.unwrap_or_else(|| Uuid::now_v7().to_string());

    let mut response = CURRENT.scope(id.clone(), next.run(request)).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert(HEADER, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Body, middleware, routing::get};
    use tower::ServiceExt;

    /// 路由直接返回真实的 `success()` 信封 —— 这样测的是「helper 与中间件接上了」，
    /// 而不是只测 `current()` 本身。
    fn app() -> Router {
        Router::new()
            .route("/", get(|| async { crate::http::error::success(serde_json::json!({ "ok": true })) }))
            .layer(middleware::from_fn(attach))
    }

    fn request_with_id(value: &str) -> Request {
        Request::builder().uri("/").header(HEADER, value).body(Body::empty()).unwrap()
    }

    async fn envelope_request_id(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        body["meta"]["request_id"].as_str().expect("meta.request_id 必须是字符串").to_owned()
    }

    #[tokio::test]
    async fn generates_id_when_client_sends_none() {
        let response = app().oneshot(Request::builder().uri("/").body(Body::empty()).unwrap()).await.unwrap();
        let header_id = response.headers().get(HEADER).unwrap().to_str().unwrap().to_owned();
        assert_eq!(header_id.len(), 36, "应为生成的 UUID：{header_id}");
        assert_eq!(envelope_request_id(response).await, header_id, "信封里的 id 与响应头必须是同一个");
    }

    #[tokio::test]
    async fn keeps_client_supplied_id() {
        let response = app().oneshot(request_with_id("gw-abc_123")).await.unwrap();
        assert_eq!(response.headers().get(HEADER).unwrap(), "gw-abc_123");
        assert_eq!(envelope_request_id(response).await, "gw-abc_123");
    }

    #[tokio::test]
    async fn rejects_malformed_id_instead_of_echoing_it() {
        // 空格 / 换行 / 超长一律不认：换成新生成的 UUID。
        for bad in ["has space", &"x".repeat(MAX_LEN + 1)] {
            let response = app().oneshot(request_with_id(bad)).await.unwrap();
            let header_id = response.headers().get(HEADER).unwrap().to_str().unwrap().to_owned();
            assert_ne!(header_id, bad);
            assert_eq!(header_id.len(), 36);
        }
    }

    #[tokio::test]
    async fn error_envelope_carries_the_same_id() {
        // 错误路径走的是 `IntoResponse for AppError`，与成功路径共用同一个占位逻辑。
        let response = app_error().oneshot(Request::builder().uri("/").body(Body::empty()).unwrap()).await.unwrap();
        let header_id = response.headers().get(HEADER).unwrap().to_str().unwrap().to_owned();
        assert_eq!(envelope_request_id(response).await, header_id);
    }

    fn app_error() -> Router {
        Router::new()
            .route("/", get(|| async { crate::http::error::AppError::not_found("没有") }))
            .layer(middleware::from_fn(attach))
    }

    #[test]
    fn placeholder_outside_request_scope() {
        assert_eq!(current_or_placeholder(), "no-request");
    }
}
