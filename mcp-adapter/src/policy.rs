//! 前置策略钩子：写工具在发 HTTP 到后端**之前**，先问本机审批服务。
//!
//! ⚠️ 这是「动手前审核」，跟服务端 `pending_change` 的「事后审核」是两回事：
//!    本模块拦下时请求根本没出这台机器，后端不会收到任何写请求。
//!
//! # 配置
//!
//! - `PROJECTY_TOOL_POLICY_URL`：本机审批端点（如 `http://127.0.0.1:7861/policy`）。
//!   **留空 = 钩子关闭**，行为与未改造前完全一致（向后兼容）。
//! - `PROJECTY_TOOL_POLICY_SESSION`：会话标识。同一标识下的「始终允许」由审批端记忆；
//!   留空则退回 agent 名，再退回 `default`。
//!
//! # 协议（POST JSON → JSON）
//!
//! 请求：`{ tool, args, title, high_risk, session, agent, connection, thread_id }`
//! 响应：`{ "decision": "allow" | "deny", "reason"?: string }`
//!
//! ⚠️ **所有授权卡 / 选项卡都常驻等人，没有超时**（2026-11-25 用户拍板）。审批请求
//! 刻意**不设** HTTP 超时，也不给审批端传等待上限 —— 本机确认框同样没有倒计时。
//! 人多久之后点「允许」，那一笔写就多久之后放行；只有请求真的断开（客户端退出）
//! 审批端才收卡。执行请求自己的 30s 网络超时在 `client.rs`，两者不是一回事。
//!
//! # fail closed
//!
//! 配了 URL 但端点连不上 / 超时 / 返回非 2xx / 响应不合法 / decision 不认识 —— 一律**拒绝写入**，
//! 并在给模型的文本里说清「没执行、没落库」。绝不因为审批服务缺席就静默放行。

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{telemetry, write_policy};

fn non_empty(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// 审批请求体。**刻意不带任何超时 / 倒计时字段**（2026-11-25 用户拍板）：
/// 所有授权卡 / 选项卡都跟 ask_user 一样常驻等人，没有任何一类判死。
fn approval_request_body(
    tool: &str,
    args: &Map<String, Value>,
    session: &str,
    agent: Option<&str>,
    connection: Option<&str>,
    thread_id: Option<&str>,
) -> Value {
    json!({
        "tool": tool,
        "args": args,
        "title": write_policy::title(tool),
        "high_risk": write_policy::is_high_risk(tool),
        "session": session,
        "agent": agent,
        "connection": connection,
        "thread_id": thread_id,
    })
}

/// ingest 文件里写的是上报口 `/api/mcp/events`，派生成同主机的审批口。
/// 显式配的 URL 三种形态都接受：根、events 口、policy 口。
fn policy_url(raw: &str) -> String {
    let base = raw.trim_end_matches('/');
    if base.ends_with("/api/mcp/policy") {
        base.to_owned()
    } else if let Some(root) = base.strip_suffix("/api/mcp/events") {
        format!("{root}/api/mcp/policy")
    } else {
        format!("{base}/api/mcp/policy")
    }
}

#[derive(Clone)]
pub struct Policy {
    /// 完整审批 URL（含 `/api/mcp/policy`）。
    endpoint: String,
    /// 本机 ingest token：外层 middleware 认它，不走界面 token。
    token: String,
    session: String,
    /// 归属：agentd 注入的 connection / thread（外部客户端通常拿不到，留空）。
    connection: Option<String>,
    thread_id: Option<String>,
    /// 不设超时：云端授权卡常驻等人，人多久之后点「允许」都算数。
    http: reqwest::Client,
}

impl std::fmt::Debug for Policy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Policy")
            .field("endpoint", &self.endpoint)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl Policy {
    /// 构造策略钩子。
    ///
    /// 入口来源（按优先级）：
    /// 1. `PROJECTY_TOOL_POLICY_URL` + `PROJECTY_TOOL_POLICY_TOKEN` —— 显式覆盖，联调用；
    /// 2. `~/.projecty/agentd-ingest.json` —— 朴捷助手启动时写的本机入口。
    ///
    /// 两者都没有 = 没装助手 / 助手没在跑 ⇒ 返回 None，钩子不存在，行为与改造前一致。
    /// 这样「装了朴捷助手」本身就是开关，用户不需要在 MCP 配置里多写一行。
    pub fn from_env() -> Option<Self> {
        // 内置助手自己起的 MCP 子进程带这个标记：它已在 Rig 包装层做了一次云端写门阀，
        // 再叠一层 companion 钩子就会对同一笔写问两次人。
        if non_empty(std::env::var("PROJECTY_TOOL_POLICY_DISABLED").ok())
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        {
            return None;
        }
        let (base, token) = match (
            non_empty(std::env::var("PROJECTY_TOOL_POLICY_URL").ok()),
            non_empty(std::env::var("PROJECTY_TOOL_POLICY_TOKEN").ok()),
        ) {
            (Some(url), Some(t)) => (url, t),
            _ => {
                let text = std::fs::read_to_string(telemetry::ingest_file()?).ok()?;
                telemetry::parse_endpoint(&text)?
            }
        };
        // 入口文件里的默认连接名（外部客户端 env 被清，靠它归属门阀卡）。
        let file_connection = telemetry::ingest_file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| {
                v.get("connection")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| non_empty(Some(s.to_owned())))
            });
        let endpoint = policy_url(&base);
        let session = non_empty(std::env::var("PROJECTY_TOOL_POLICY_SESSION").ok())
            .unwrap_or_else(|| "default".to_owned());
        // reqwest 默认无超时 —— 云端选项卡要的就是「一直等」。以前这里设了 600s，
        // 人没及时点时 Cursor 先拿到 timeout，后面再点允许已经送不到（2026-11-25 报）。
        let http = reqwest::Client::builder().build().ok()?;
        Some(Self {
            endpoint,
            token,
            session,
            connection: non_empty(std::env::var("PROJECTY_AGENTD_CONNECTION").ok())
                .or(file_connection),
            thread_id: non_empty(std::env::var("PROJECTY_AGENTD_THREAD").ok()),
            http,
        })
    }

    /// 供测试/内嵌使用：显式指定端点与会话。
    #[cfg(test)]
    fn new(endpoint: &str, session: &str) -> Self {
        Self {
            endpoint: endpoint.trim_end_matches('/').to_owned(),
            token: "test-token".to_owned(),
            session: session.to_owned(),
            connection: None,
            thread_id: None,
            // 测试里连的是 127.0.0.1:1（立刻 connection refused），不需要超时兜底。
            http: reqwest::Client::builder().build().expect("client"),
        }
    }

    /// 启动日志里显示端点，不带会话等敏感信息。
    pub fn endpoint_display(&self) -> &str {
        &self.endpoint
    }

    /// 检查一次工具调用。读工具直接返回 `Ok(())`，不发请求。
    ///
    /// `agent` 只用于请求体展示（审批卡上写「谁发起的」），不影响判定。
    pub async fn check(
        &self,
        tool: &str,
        args: &Map<String, Value>,
        agent: Option<&str>,
    ) -> std::result::Result<(), String> {
        if !write_policy::is_write_tool(tool) {
            return Ok(());
        }
        // 注意：approve/reject_pending_change 也是写工具、也是高风险 —— AI 主动批单子时
        // 同样要先问人。跟内置助手 `is_high_risk_tool` 口径一致，不在这里开后门。

        let body = approval_request_body(
            tool,
            args,
            &self.session,
            agent,
            self.connection.as_deref(),
            self.thread_id.as_deref(),
        );

        let url = &self.endpoint;
        let resp = match self
            .http
            .post(url)
            .header("X-Projecty-Ingest", &self.token)
            .json(&body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return Err(format!(
                    "本地审批服务不可用（{e}）：这次「{}」**没有执行、没有落库**。\\
                     请确认朴捷助手在运行、策略端点 {url} 可访问；不要改用别的工具绕过去。",
                    write_policy::title(tool)
                ));
            }
        };
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        Self::decision_from_response(status.as_u16(), &text, tool)
    }

    /// 解析审批响应。抽成纯函数便于穷尽测试。
    fn decision_from_response(
        status: u16,
        body: &str,
        tool: &str,
    ) -> std::result::Result<(), String> {
        let title = write_policy::title(tool);
        if !(200..300).contains(&status) {
            return Err(format!(
                "本地审批服务返回 HTTP {status}：这次「{title}」**没有执行、没有落库**。不要改用别的工具绕过去。"
            ));
        }
        #[derive(Deserialize)]
        struct Reply {
            decision: String,
            #[serde(default)]
            reason: String,
        }
        let reply: Reply = match serde_json::from_str(body) {
            Ok(r) => r,
            Err(_) => {
                return Err(format!(
                    "本地审批服务返回了无法解析的响应：这次「{title}」**没有执行、没有落库**。不要改用别的工具绕过去。"
                ));
            }
        };
        match reply.decision.as_str() {
            "allow" => Ok(()),
            "deny" => {
                let why = if reply.reason.trim().is_empty() {
                    "人没允许".to_owned()
                } else {
                    reply.reason.trim().to_owned()
                };
                Err(format!(
                    "{why}：这次「{title}」**没有执行、没有落库**。停在这一步等人，别自己改用别的工具再试。"
                ))
            }
            other => Err(format!(
                "本地审批服务返回了不认识的判定「{other}」：这次「{title}」**没有执行、没有落库**。不要改用别的工具绕过去。"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_url_from_all_endpoint_shapes() {
        assert_eq!(
            policy_url("http://127.0.0.1:7861"),
            "http://127.0.0.1:7861/api/mcp/policy"
        );
        assert_eq!(
            policy_url("http://127.0.0.1:7861/api/mcp/events"),
            "http://127.0.0.1:7861/api/mcp/policy"
        );
        assert_eq!(
            policy_url("http://127.0.0.1:7861/api/mcp/policy"),
            "http://127.0.0.1:7861/api/mcp/policy"
        );
        assert_eq!(
            policy_url("http://127.0.0.1:7861/"),
            "http://127.0.0.1:7861/api/mcp/policy"
        );
    }

    #[test]
    fn approval_wait_has_no_deadline() {
        let body = approval_request_body(
            "create_task",
            &Map::new(),
            "s",
            Some("cursor"),
            Some("总裁"),
            Some("e931"),
        );
        // 所有卡都常驻等人：请求体里不能有任何超时 / 倒计时字段。以前这里带
        // timeout_secs=570，人没及时点时卡到点被收，后来点允许已经送不到。
        assert!(
            body.get("timeout_secs").is_none(),
            "请求体不能带 timeout_secs：{body}"
        );
        assert_eq!(body.get("tool").and_then(Value::as_str), Some("create_task"));
    }

    #[test]
    fn allow_passes() {
        assert!(
            Policy::decision_from_response(200, r#"{"decision":"allow"}"#, "create_task").is_ok()
        );
    }

    #[test]
    fn deny_mentions_no_write() {
        let e = Policy::decision_from_response(
            200,
            r#"{"decision":"deny","reason":"人点了拒绝"}"#,
            "delete_task",
        )
        .unwrap_err();
        assert!(e.contains("人点了拒绝"), "{e}");
        assert!(e.contains("没有执行、没有落库"), "{e}");
    }

    #[test]
    fn fail_closed_on_bad_status_or_body() {
        for (status, body) in [
            (500, r#"{"decision":"allow"}"#),
            (200, "not json"),
            (200, r#"{"decision":"maybe"}"#),
            (200, "{}"),
        ] {
            let e = Policy::decision_from_response(status, body, "create_task").unwrap_err();
            assert!(e.contains("没有执行、没有落库"), "{status} {body} => {e}");
        }
    }

    #[tokio::test]
    async fn read_tool_never_calls_endpoint() {
        let p = Policy::new("http://127.0.0.1:1", "s");
        let empty = Map::new();
        assert!(p.check("get_task", &empty, None).await.is_ok());
    }

    #[tokio::test]
    async fn unreachable_endpoint_fails_closed() {
        let p = Policy::new("http://127.0.0.1:1", "s");
        let empty = Map::new();
        let e = p.check("create_task", &empty, None).await.unwrap_err();
        assert!(e.contains("没有执行、没有落库"), "{e}");
    }
}
