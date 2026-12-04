//! Projecty MCP Adapter Server
//!
//! 独立进程, 实现 MCP 协议 (stdio 或 Streamable HTTP), 将 Agent 的 tool 调用翻译为 HTTP 请求到 Projecty Open API。
//! 身份通过 API Key 透传, 不做业务逻辑、不存状态。
//!
//! 启动方式 (stdio, 默认):
//!
//! ```bash
//! PROJECTY_API_URL=http://localhost:8080 \
//! PROJECTY_API_KEY=proj_xxxx... \
//! AGENT_NAME=cursor \
//! AGENT_MODEL=claude-4 \
//! projecty-mcp
//! ```
//!
//! 启动方式 (Streamable HTTP, 与 stdio 互斥):
//!
//! ```bash
//! projecty-mcp --http --http-port 7860
//! # 端点: POST /mcp (JSON), DELETE /mcp (结束 session)
//! # session 通过 Mcp-Session-Id header 传递 (initialize 响应时由服务端分配)
//! ```

use crate::client::{AgentInfo, ApiClient, CliOverrides};
use clap::Parser;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};

/// 当前 MCP Adapter 版本：发布流水线交叉编译时通过 `PROJECTY_VERSION` 注入；
/// `cargo build` 直接跑回落 `"dev"`。
/// `--version`、`serverInfo.version` 和启动自更新（selfupdate）都以它为准。
pub const VERSION: &str = match option_env!("PROJECTY_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => "dev",
};

mod client;
mod collab;
mod policy;
mod prompts;
mod selfupdate;
mod telemetry;
mod tools;
mod write_policy;

#[derive(Debug, Parser)]
// version = VERSION:让 `--version` 直接吐上面注入的版本号（clap 打印格式 "projecty-mcp vX",
// agentd 取最后一个空白分隔的 token 解析）。⚠️ 别手写字段模拟 —— clap 的 version flag
// 会在必填校验前提前退出,旧二进制没有它时会以 exit 2 快速报错,agentd 两种结果都能兜住。
#[command(name = "projecty-mcp", version = VERSION)]
struct Cli {
    #[arg(
        long,
        env = "PROJECTY_API_URL",
        default_value = "http://localhost:8080"
    )]
    api_url: String,
    #[arg(long, env = "PROJECTY_API_KEY")]
    api_key: String,
    /// 可选: 覆盖 MCP clientInfo 中的 agent name。
    /// 某些 Agent (如 Codex CLI) 不发 clientInfo, 用环境变量兜底。
    #[arg(long, env = "AGENT_NAME")]
    agent_name: Option<String>,
    /// 可选: Agent 版本号 (覆盖 clientInfo)。
    #[arg(long, env = "AGENT_VERSION")]
    agent_version: Option<String>,
    /// 可选: Agent 使用的模型名, 便于审计时区分 (如 claude-4 / gpt-5)。
    #[arg(long, env = "AGENT_MODEL")]
    agent_model: Option<String>,
    /// 启用 Streamable HTTP 传输 (默认 stdio)。两种传输互斥: 指定 --http 即进入 HTTP 服务模式。
    #[arg(long, env = "PROJECTY_MCP_HTTP")]
    http: bool,
    /// HTTP 模式监听端口。
    #[arg(long, env = "PROJECTY_MCP_HTTP_PORT", default_value = "7860")]
    http_port: u16,
}

/// Agent 身份元数据已移至 client.rs (避免循环引用)

#[derive(Clone)]
struct McpApp {
    client: ApiClient,
    agent_info: Arc<tokio::sync::Mutex<AgentInfo>>,
    telemetry: telemetry::Telemetry,
    /// 前置策略钩子。发现不到本机 companion（没装助手 / 助手没在跑）时为 None，
    /// 行为与改造前一致。
    policy: Option<policy::Policy>,
}

impl std::fmt::Debug for McpApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpApp").finish()
    }
}

#[derive(Debug)]
enum McpError {
    Parse(String),
    Method(String),
    InvalidParams(String),
}

impl McpError {
    fn code(&self) -> i32 {
        match self {
            McpError::Parse(_) => -32700,
            McpError::Method(_) => -32601,
            McpError::InvalidParams(_) => -32602,
        }
    }
    fn message(&self) -> &str {
        match self {
            McpError::Parse(s) | McpError::Method(s) | McpError::InvalidParams(s) => s,
        }
    }
}

type ToolArgs = Map<String, Value>;

async fn handle_request(app: &McpApp, req: Value, overrides: &CliOverrides) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = match req.get("method").and_then(|v| v.as_str()) {
        Some(m) => m.to_owned(),
        None => return Some(err_resp(id, McpError::Parse("missing method".into()))),
    };
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    let result = match method.as_str() {
        "initialize" => {
            // 存 MCP clientInfo (外部 Agent 自报的 name/version)
            let client_info = params.get("clientInfo").cloned();
            let mut info = app.agent_info.lock().await;
            info.merge(client_info.as_ref(), overrides);
            tracing::info!(?info, "agent info resolved from initialize + env");

            // instructions 是注入 agent system prompt 的主通道 (协议 2025-03-26 原生字段),
            // prompts 是可发现性机制 (各 client 支持度不一), 两层内容不互相依赖 (docs/17 §3.2)。
            Ok(json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {
                    "tools": { "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": { "name": "projecty-mcp", "version": VERSION },
                "instructions": prompts::instructions()
            }))
        }
        "notifications/initialized" => return None,
        "ping" => Ok(Value::Null),
        "tools/list" => Ok(json!({ "tools": tools::all_tools() })),
        "tools/call" => handle_tools_call(app, params).await,
        "prompts/list" => Ok(prompts::list()),
        "prompts/get" => prompts::get(&params).map_err(McpError::InvalidParams),
        _ => {
            return Some(err_resp(
                id,
                McpError::Method(format!("unknown method: {method}")),
            ));
        }
    };

    let resp = match result {
        Ok(r) => {
            let mut resp = json!({ "jsonrpc": "2.0", "result": r });
            if let Some(id) = id {
                resp["id"] = id;
            }
            resp
        }
        Err(e) => err_resp(id, e),
    };
    Some(resp)
}

fn err_resp(id: Option<Value>, e: McpError) -> Value {
    let mut resp = json!({
        "jsonrpc": "2.0",
        "error": { "code": e.code(), "message": e.message() },
    });
    if let Some(id) = id {
        resp["id"] = id;
    }
    resp
}

async fn handle_tools_call(app: &McpApp, params: Value) -> Result<Value, McpError> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| McpError::InvalidParams("missing tool name".into()))?
        .to_owned();
    let args: ToolArgs = params
        .get("arguments")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();

    // 本机桌面端「动态」实时展示：开始 / 结束各一条，best-effort，不影响调用本身。
    let call_id = uuid::Uuid::new_v4().to_string();
    let started = Instant::now();
    app.telemetry.start(&call_id, &name, &args);

    // ── 前置策略钩子（动手前审核）──
    // 只管写工具；读工具直接放行。发现不到本机 companion 时 Policy 不存在，零行为变化。
    // 拦下时请求还没出本机，后端收不到任何写请求 —— 与服务端 pending_change 的事后审核
    // 是两条完全不同的路径。
    if let Some(p) = &app.policy {
        let agent_name = { app.agent_info.lock().await.name.clone() };
        match p.check(&name, &args, agent_name.as_deref()).await {
            Ok(()) => {}
            Err(reason) => {
                app.telemetry
                    .finish(&call_id, &name, started, false, &reason);
                // 用 MCP tool result 的文本把「没执行、别绕路」说给模型，和内置助手门阀
                // 拒绝时的措辞一致；不用 JSON-RPC error，避免客户端当成协议故障重试。
                return Ok(json!({
                    "content": [{ "type": "text", "text": reason }],
                    "isError": false
                }));
            }
        }
    }

    // 工具执行错误(含 4xx/409 等业务反馈)按 MCP 规范返回 isError=true 的 result,
    // 让 agent 读到错误内容并自我修正(如版本冲突后重读重试); JSON-RPC error 只留给协议层错误。
    match tools::call_tool(app, &name, args).await {
        Ok(text) => {
            app.telemetry.finish(&call_id, &name, started, true, &text);
            Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": false }))
        }
        Err(e) => {
            let msg = e.to_string();
            app.telemetry.finish(&call_id, &name, started, false, &msg);
            Ok(json!({ "content": [{ "type": "text", "text": msg }], "isError": true }))
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let overrides = CliOverrides {
        agent_name: cli.agent_name.clone(),
        agent_version: cli.agent_version.clone(),
        agent_model: cli.agent_model.clone(),
    };

    if cli.http {
        tracing::info!(api_url = %cli.api_url, port = cli.http_port, "starting projecty-mcp adapter (streamable HTTP)");
        run_http(&cli, overrides).await
    } else {
        tracing::info!(api_url = %cli.api_url, "starting projecty-mcp adapter (stdio)");
        run_stdio(&cli, overrides).await
    }
}

async fn run_stdio(cli: &Cli, overrides: CliOverrides) -> anyhow::Result<()> {
    // ⚠️ 环境变量必须在**启动时**就并进 AgentInfo,不能只放在 initialize 里 merge。
    // merge() 原来只在收到 initialize 时调用,于是不走 initialize 的调用方
    // (裸 JSON-RPC 测试脚本、部分 CLI)会让 AGENT_NAME / AGENT_MODEL 完全失效 ——
    // 结果是审计日志里 agent_info 恒为 NULL,UI 只能显示 unknown。
    // 实测 2026-10-02: 577 条日志里只有 1 条有 agent_info,且正是带 env 覆盖的那次调用。
    let mut startup_info = AgentInfo::default();
    startup_info.merge(None, &overrides);
    let agent_info = Arc::new(tokio::sync::Mutex::new(startup_info));

    let client = ApiClient::new(
        cli.api_url.trim_end_matches('/'),
        &cli.api_key,
        Arc::clone(&agent_info),
    )?;

    let policy = policy::Policy::from_env();
    if let Some(p) = &policy {
        tracing::info!(endpoint = %p.endpoint_display(), "前置策略钩子已启用：写工具先问本机审批服务");
    }
    let app = Arc::new(McpApp {
        client,
        agent_info,
        telemetry: telemetry::Telemetry::from_env(),
        policy,
    });

    // 只接 MCP 的用户没有常驻进程，客户端每次拉起我们就是唯一的更新时机。
    // 后台跑、不阻塞 initialize；换掉的是下一次启动那份文件。HTTP 模式是有意启动的服务，
    // 不替使用者自作主张替换它。
    selfupdate::spawn(&cli.api_url);

    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin).lines();
    let mut writer = BufWriter::new(stdout);

    while let Some(line) = reader
        .next_line()
        .await
        .map_err(|e| anyhow::anyhow!("stdin read: {e}"))?
    {
        if line.is_empty() {
            continue;
        }
        tracing::debug!(line = %line, "recv");

        let req: Value = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "parse error");
                let mut err = json!({ "jsonrpc": "2.0", "error": { "code": -32700, "message": format!("parse error: {e}") } });
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && let Some(id) = v.get("id").cloned()
                {
                    err["id"] = id;
                }
                let _ = writer
                    .write_all((serde_json::to_string(&err)? + "\n").as_bytes())
                    .await;
                let _ = writer.flush().await;
                continue;
            }
        };

        let app = app.clone();
        let overrides = overrides.clone();
        let resp = handle_request(&app, req, &overrides).await;
        if let Some(resp) = resp {
            let mut buf = serde_json::to_string(&resp)?;
            buf.push('\n');
            writer.write_all(buf.as_bytes()).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Streamable HTTP 模式 (MCP 协议 2025-03-26)
//
// - 单端点 POST /mcp: 请求/响应均为 application/json (规范允许, 比 SSE 简单;
//   本适配器没有服务端主动推送, 不需要 SSE 长连接)。
// - 支持 JSON-RPC batch; 纯 notification 请求回 202 Accepted 无 body。
// - GET /mcp (SSE 流) 不支持, axum 自动回 405, 符合规范。
// - session: initialize (无 session header) 时服务端分配 Mcp-Session-Id;
//   后续请求必须带该 header; DELETE /mcp 由客户端主动结束 session。
// - 每个 session 一份 McpApp (独立 AgentInfo, 多 Agent 并发不互相覆盖审计身份),
//   底层 reqwest::Client 共享连接池。空闲超时被 sweep 清理。
// ---------------------------------------------------------------------------

/// HTTP session 空闲超时: 超时被清理, 客户端需重新 initialize。
const SESSION_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// MCP 规范 session header。
const SESSION_HEADER: &str = "mcp-session-id";

struct McpSession {
    app: McpApp,
    last_seen: Instant,
}

#[derive(Clone)]
struct HttpState {
    base_url: String,
    api_key: String,
    http: reqwest::Client,
    sessions: Arc<tokio::sync::Mutex<HashMap<String, McpSession>>>,
    overrides: CliOverrides,
    policy: Option<policy::Policy>,
}

async fn run_http(cli: &Cli, overrides: CliOverrides) -> anyhow::Result<()> {
    let http = client::build_http_client(&cli.api_key)?;
    let policy = policy::Policy::from_env();
    if let Some(p) = &policy {
        tracing::info!(endpoint = %p.endpoint_display(), "前置策略钩子已启用：写工具先问本机审批服务");
    }
    let state = HttpState {
        base_url: cli.api_url.trim_end_matches('/').to_owned(),
        api_key: cli.api_key.clone(),
        http,
        sessions: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        overrides,
        policy,
    };

    // 空闲 session 定期清理 (断开的客户端不会发 DELETE, 靠 sweep 兜底)
    let sessions = Arc::clone(&state.sessions);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            tick.tick().await;
            let mut sessions = sessions.lock().await;
            let before = sessions.len();
            sessions.retain(|_, s| s.last_seen.elapsed() < SESSION_IDLE_TIMEOUT);
            let removed = before - sessions.len();
            if removed > 0 {
                tracing::info!(
                    removed,
                    remaining = sessions.len(),
                    "idle mcp sessions swept"
                );
            }
        }
    });

    use axum::{Router, routing::post};
    let router = Router::new()
        .route("/mcp", post(http_post_mcp).delete(http_delete_mcp))
        .with_state(state);
    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], cli.http_port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "projecty-mcp streamable HTTP listening");
    axum::serve(listener, router).await?;
    Ok(())
}

async fn http_post_mcp(
    axum::extract::State(state): axum::extract::State<HttpState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    let session_id = headers
        .get(SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let body: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(err_resp(None, McpError::Parse(format!("parse error: {e}")))),
            )
                .into_response();
        }
    };

    let (reqs, is_batch) = match body {
        Value::Array(arr) => (arr, true),
        v => (vec![v], false),
    };
    if reqs.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(err_resp(None, McpError::Parse("empty batch".into()))),
        )
            .into_response();
    }

    // 解析 session: 带 header → 查找; 不带 → 必须含 initialize (新建 session)
    let mut new_session_id: Option<String> = None;
    let app = if let Some(sid) = &session_id {
        let mut sessions = state.sessions.lock().await;
        match sessions.get_mut(sid) {
            Some(s) => {
                s.last_seen = Instant::now();
                s.app.clone()
            }
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    axum::Json(err_resp(
                        None,
                        McpError::InvalidParams("session not found (expired or unknown)".into()),
                    )),
                )
                    .into_response();
            }
        }
    } else {
        let has_initialize = reqs
            .iter()
            .any(|r| r.get("method").and_then(|m| m.as_str()) == Some("initialize"));
        if !has_initialize {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(err_resp(
                    None,
                    McpError::InvalidParams(
                        "missing Mcp-Session-Id header (send initialize first)".into(),
                    ),
                )),
            )
                .into_response();
        }
        // 新 session: 独立 AgentInfo (环境变量先并入, initialize 的 clientInfo 由 handle_request merge)
        let mut info = AgentInfo::default();
        info.merge(None, &state.overrides);
        let agent_info = Arc::new(tokio::sync::Mutex::new(info));
        let app = McpApp {
            client: ApiClient::with_shared(
                state.http.clone(),
                &state.base_url,
                &state.api_key,
                Arc::clone(&agent_info),
            ),
            agent_info,
            telemetry: telemetry::Telemetry::from_env(),
            policy: state.policy.clone(),
        };
        let sid = uuid::Uuid::new_v4().to_string();
        state.sessions.lock().await.insert(
            sid.clone(),
            McpSession {
                app: app.clone(),
                last_seen: Instant::now(),
            },
        );
        tracing::info!(session_id = %sid, "mcp session created");
        new_session_id = Some(sid);
        app
    };

    let mut responses = Vec::new();
    for req in reqs {
        if let Some(resp) = handle_request(&app, req, &state.overrides).await {
            responses.push(resp);
        }
    }

    let sid_header = new_session_id
        .or(session_id)
        .and_then(|sid| axum::http::HeaderValue::from_str(&sid).ok());

    // 纯 notification → 202 Accepted 无 body (MCP Streamable HTTP 规范)
    if responses.is_empty() {
        let mut resp = StatusCode::ACCEPTED.into_response();
        if let Some(v) = sid_header {
            resp.headers_mut().insert(SESSION_HEADER, v);
        }
        return resp;
    }

    let payload = if is_batch {
        Value::Array(responses)
    } else {
        responses.into_iter().next().unwrap()
    };
    let mut resp = (StatusCode::OK, axum::Json(payload)).into_response();
    if let Some(v) = sid_header {
        resp.headers_mut().insert(SESSION_HEADER, v);
    }
    resp
}

async fn http_delete_mcp(
    axum::extract::State(state): axum::extract::State<HttpState>,
    headers: axum::http::HeaderMap,
) -> axum::http::StatusCode {
    use axum::http::StatusCode;

    let Some(sid) = headers.get(SESSION_HEADER).and_then(|v| v.to_str().ok()) else {
        return StatusCode::BAD_REQUEST;
    };
    if state.sessions.lock().await.remove(sid).is_some() {
        tracing::info!(session_id = %sid, "mcp session terminated by client");
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    }
}
