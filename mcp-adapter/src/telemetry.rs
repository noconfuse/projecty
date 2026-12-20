//! 本机「动态」上报：把每次 MCP 工具调用 best-effort 推给桌面端 agentd。
//!
//! 外部 CLI 调 MCP 是「CLI 进程 → 这个 stdio 子进程 → 后端」，agentd 看不到中间这一层；
//! 只有写操作会以 `operation_logs` 的形式被活动流采到，纯读工具（get_task / search_tasks…）
//! 完全不可见。用户要的是「这一轮调了什么、结果是什么、现在还在跑吗」——所以 agentd
//! 拉起终端时注入 `PROJECTY_AGENTD_EVENTS_*` 环境变量，这里把 start / end 两条事件
//! POST 回本机（随机 token 守卫）。
//!
//! ⚠️ 但 **Cursor 这类 CLI 起 MCP 子进程时会把我们的 env 全清掉**（2026-10-25 实测：
//!    子进程环境里只有 mcp.json 里那几条 `PROJECTY_API_URL/KEY`，连 HOME/PATH 都没有）。
//!    所以还有第二条路：agentd 每次启动把入口写进 `~/.projecty/agentd-ingest.json`，
//!    这里读不到环境变量就按它回连；同时带上**自己的 pid**，agentd 沿父进程链找回是哪条
//!    终端（→ 哪条连接 / 会话）。
//!
//! 判定原则：**绝不阻塞或影响工具调用**。请求超时 1 秒、失败只记 debug。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

const ARGS_PREVIEW_MAX: usize = 2000;
const RESULT_PREVIEW_MAX: usize = 600;

#[derive(Clone, Default)]
pub struct Telemetry {
    /// agentd 注入的入口（它有就优先用它 —— 多开 agentd 时不会串到别的实例）。
    url: Option<String>,
    token: Option<String>,
    connection: Option<String>,
    thread_id: Option<String>,
    term: Option<String>,
    http: Option<reqwest::Client>,
}

impl Telemetry {
    pub fn from_env() -> Self {
        // 本机回环：1 秒足够；连不上（agentd 已退）就安静放弃，别拖累 CLI 的工具调用。
        let http = reqwest::Client::builder()
            .timeout(Duration::from_millis(1000))
            .build()
            .ok();
        Self {
            url: non_empty(std::env::var("PROJECTY_AGENTD_EVENTS_URL").ok()),
            token: non_empty(std::env::var("PROJECTY_AGENTD_EVENTS_TOKEN").ok()),
            connection: non_empty(std::env::var("PROJECTY_AGENTD_CONNECTION").ok()),
            thread_id: non_empty(std::env::var("PROJECTY_AGENTD_THREAD").ok()),
            term: non_empty(std::env::var("PROJECTY_AGENTD_TERM").ok()),
            http,
        }
    }

    /// 这次调用发起了（对应界面上的「运行中」转圈）。
    pub fn start(&self, id: &str, tool: &str, args: &Map<String, Value>) {
        let args = serde_json::to_string(args)
            .ok()
            .map(|s| truncate(&s, ARGS_PREVIEW_MAX));
        self.post(json!({
            "id": id,
            "phase": "start",
            "tool": tool,
            "args": args,
            "at": chrono::Utc::now().to_rfc3339(),
        }));
    }

    /// 结果回来了：`ok=false` 时把错误原文也带上（界面展开看）。
    pub fn finish(&self, id: &str, tool: &str, started: Instant, ok: bool, text: &str) {
        let duration_ms = started.elapsed().as_millis() as u64;
        self.post(json!({
            "id": id,
            "phase": "end",
            "tool": tool,
            "at": chrono::Utc::now().to_rfc3339(),
            "is_error": !ok,
            "result": truncate(text, RESULT_PREVIEW_MAX),
            "error": if ok { Value::Null } else { Value::String(truncate(text, RESULT_PREVIEW_MAX * 2)) },
            "duration_ms": duration_ms,
        }));
    }

    /// 入口：环境变量优先；没有（被 CLI 清掉了）就每次现读磁盘 —— agentd 重启后
    /// 端口和 token 都会变，缓存住反而连不上。
    fn endpoint(&self) -> Option<(String, String)> {
        if let (Some(url), Some(token)) = (self.url.as_ref(), self.token.as_ref()) {
            return Some((url.clone(), token.clone()));
        }
        let text = std::fs::read_to_string(ingest_file()?).ok()?;
        parse_endpoint(&text)
    }

    fn post(&self, mut body: Value) {
        let (Some((url, token)), Some(http)) = (self.endpoint(), self.http.clone()) else {
            return;
        };
        if let Some(obj) = body.as_object_mut() {
            obj.insert("connection".into(), json!(self.connection));
            obj.insert("thread_id".into(), json!(self.thread_id));
            obj.insert("term".into(), json!(self.term));
            // 环境变量被 CLI 清掉时，agentd 靠它沿父进程链认出是哪条终端。
            obj.insert("pid".into(), json!(std::process::id()));
        }
        tokio::spawn(async move {
            let r = http
                .post(url)
                .header("X-Projecty-Ingest", token)
                .json(&body)
                .send()
                .await;
            if let Err(e) = r {
                tracing::debug!(error = %e, "activity event post failed");
            }
        });
    }
}

/// `~/.projecty/agentd-ingest.json` —— agentd 启动时写下的本机上报入口。
///
/// ⚠️ 不能只信 `HOME`：Cursor 起子进程时连 HOME 都清掉，得退回 passwd 里的 home。
pub(crate) fn ingest_file() -> Option<PathBuf> {
    Some(home_dir()?.join(".projecty").join("agentd-ingest.json"))
}

#[cfg(unix)]
pub(crate) fn home_dir() -> Option<PathBuf> {
    if let Some(h) = non_empty(std::env::var("HOME").ok()) {
        return Some(PathBuf::from(h));
    }
    passwd_home()
}

/// HOME 被清掉时从 passwd 拿（Cursor 起 MCP 子进程时连 HOME 都不给）。
#[cfg(unix)]
fn passwd_home() -> Option<PathBuf> {
    // SAFETY: `getpwuid_r` 是可重入版本，结果落在自带的 buf 里；读到的 `pw_dir`
    // 指向 buf，随后立刻拷成 String。
    unsafe {
        let mut buf = vec![0u8; 4096];
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(
            libc::getuid(),
            &mut pw,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut out,
        );
        if rc != 0 || out.is_null() || pw.pw_dir.is_null() {
            return None;
        }
        let s = std::ffi::CStr::from_ptr(pw.pw_dir).to_str().ok()?;
        non_empty(Some(s.to_owned())).map(PathBuf::from)
    }
}

#[cfg(not(unix))]
pub(crate) fn home_dir() -> Option<PathBuf> {
    non_empty(std::env::var("USERPROFILE").ok()).map(PathBuf::from)
}

pub(crate) fn parse_endpoint(text: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let url = v.get("url")?.as_str()?.trim().to_owned();
    let token = v.get("token")?.as_str()?.trim().to_owned();
    (!url.is_empty() && !token.is_empty()).then_some((url, token))
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// 按字符截断（别切在 UTF-8 中间）；超长补省略号。
fn truncate(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_is_char_safe() {
        let s = "中文".repeat(100);
        let out = truncate(&s, 5);
        assert_eq!(out.chars().count(), 6, "5 个字符 + 省略号");
        assert!(out.ends_with('…'));
    }

    #[test]
    fn telemetry_is_disabled_without_env() {
        // 测试进程通常不注入这两个变量；即便注入了，我们也不断言具体值。
        let t = Telemetry::from_env();
        if std::env::var("PROJECTY_AGENTD_EVENTS_URL").is_err()
            && std::env::var("PROJECTY_AGENTD_EVENTS_TOKEN").is_err()
        {
            assert!(t.url.is_none(), "没有环境变量时不该从上环境变量里拿入口");
        }
    }

    #[test]
    fn parse_endpoint_needs_both_fields() {
        assert_eq!(
            parse_endpoint(r#"{"url":"http://127.0.0.1:9/api/mcp/events","token":"t"}"#),
            Some(("http://127.0.0.1:9/api/mcp/events".into(), "t".into()))
        );
        assert!(parse_endpoint("not json").is_none());
        assert!(parse_endpoint(r#"{"url":"","token":"t"}"#).is_none());
        assert!(parse_endpoint(r#"{"url":"http://x"}"#).is_none());
    }

    /// Cursor 会把 HOME 一起清掉 —— 这时候必须还能从 passwd 找到家目录，
    /// 否则磁盘上的入口文件根本读不到（动态就永远不亮）。
    #[test]
    #[cfg(unix)]
    fn passwd_home_works_without_home_env() {
        let h = passwd_home().expect("unix 上应从 passwd 拿到 home");
        assert!(h.is_absolute(), "{h:?} 该是绝对路径");
    }
}
