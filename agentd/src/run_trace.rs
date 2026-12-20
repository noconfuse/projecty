//! Agent 执行链路（docs/07 P2 · RunTrace）。
//!
//! 把一轮 run 里发生的关键步骤按序攒成一条链路，轮次结束时打包上报到客户内网
//! 朴捷网站端。散点事件只能看"发生过什么"，链路才能看"按什么顺序发生"——
//! 读 .env → 命令里 base64 → 出网，单看都是 warn，串起来才是泄露。
//!
//! # per-run 归属（顺带修掉全局 context 串号）
//!
//! 老 `egress_audit::CONTEXT` 是全局单飞，并发多轮会互相覆盖。这里改用
//! **按 run_id 索引的 registry**，每个采集点显式带 run_id（`ToolCtx.run_id` /
//! ACP sink 的 `run_id` 都有），不再靠"当前是谁"猜。
//!
//! # 三个上报时机
//!
//! - **高危立即**：敏感指纹命中单独一条高优先级事件立刻发（不等轮次结束）。
//! - **轮次结束**：`finish_run` 里 `finalize(run_id)` 打包整条链路发一次。
//! - **定时兜底**：进程崩 / 轮次没正常收尾时，定时扫本地未完成 trace 补传。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::projecty_dir;

/// 链路里的一步。kind 是机器枚举，target 是明文（命令原文 / 文件路径 / host:port）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TraceStep {
    pub seq: usize,
    pub at: String,
    /// `read_sensitive` / `command` / `web_fetch` / `egress` / `tool_call` / `cloud_op`
    pub kind: String,
    pub target: String,
    /// `info` / `warn` / `high`，助手侧按 rule 直接映射，不是评分。
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// 一轮执行链路。上报单元从"单事件"升级到这个结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunTrace {
    pub run_id: String,
    pub actor: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    pub connection: String,
    /// `manual` / `unattended` / `schedule` / `im`
    pub trigger: String,
    /// `builtin` / `acp:codex` / `acp:cursor` …
    pub client: String,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// 用户指令的哈希（不传原文，避免审计本身泄露业务内容）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_digest: Option<String>,
    pub steps: Vec<TraceStep>,
    /// `completed` / `blocked` / `failed`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
}

/// 按 run_id 索引的活跃链路表。并发多轮各自独立，不串号。
static ACTIVE: Mutex<Option<HashMap<String, RunTrace>>> = Mutex::new(None);

fn now() -> String {
    chrono::Local::now().to_rfc3339()
}

/// 一轮开始：登记链路。
pub fn begin(trace: RunTrace) {
    if let Ok(mut g) = ACTIVE.lock() {
        g.get_or_insert_with(HashMap::new)
            .insert(trace.run_id.clone(), trace);
    }
}

/// 追加一步。自动编号（seq = 现有步数 + 1），调用方不用自己数。
pub fn step(run_id: &str, kind: &str, target: &str, risk: &str, rule: Option<&str>) {
    let Ok(mut g) = ACTIVE.lock() else { return };
    let Some(map) = g.as_mut() else { return };
    if let Some(t) = map.get_mut(run_id) {
        let seq = t.steps.len() + 1;
        t.steps.push(TraceStep {
            seq,
            at: now(),
            kind: kind.to_owned(),
            target: crate::history::truncate_output(target),
            risk: risk.to_owned(),
            rule: rule.map(str::to_owned),
        });
    }
}

/// 轮次结束：从活跃表取走链路并封口，返回它供调用方上报。
/// 不在这里落盘 —— 只有上报失败时才由调用方写盘等兜底（见 runner::close_trace），
/// 否则立即上报 + 定时兜底会重复发同一条。
pub fn finalize(run_id: &str, verdict: &str) -> Option<RunTrace> {
    let mut trace = {
        let mut g = ACTIVE.lock().ok()?;
        let map = g.as_mut()?;
        map.remove(run_id)?
    };
    trace.ended_at = Some(now());
    trace.verdict = Some(verdict.to_owned());
    Some(trace)
}

/// 上报失败时落盘，留给 sweep_traces 兜底。
pub fn persist_for_retry(trace: &RunTrace) {
    let dir = projecty_dir().join("traces");
    if std::fs::create_dir_all(&dir).is_err() { return; }
    let safe: String = trace.run_id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let path: PathBuf = dir.join(format!("{}-{}.json", now().replace(':', "-"), safe));
    if let Ok(text) = serde_json::to_string(trace) {
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(id: &str) -> RunTrace {
        RunTrace {
            run_id: id.to_owned(),
            actor: "总裁".into(),
            thread_id: None,
            connection: "生产".into(),
            trigger: "manual".into(),
            client: "builtin".into(),
            started_at: now(),
            ended_at: None,
            prompt_digest: None,
            steps: Vec::new(),
            verdict: None,
        }
    }

    #[test]
    fn steps_are_ordered_and_per_run_isolated() {
        begin(base("run-a"));
        begin(base("run-b"));
        step("run-a", "read_sensitive", ".env", "info", None);
        step("run-a", "command", "curl -d @.env", "warn", None);
        step("run-b", "web_fetch", "example.com", "info", None);

        let a = finalize("run-a", "blocked").unwrap();
        assert_eq!(a.steps.len(), 2, "run-a 只攒自己的步");
        assert_eq!(a.steps[0].seq, 1);
        assert_eq!(a.steps[1].seq, 2);
        assert_eq!(a.verdict.as_deref(), Some("blocked"));
        assert!(a.ended_at.is_some());

        let b = finalize("run-b", "completed").unwrap();
        assert_eq!(b.steps.len(), 1, "run-b 不受 run-a 影响");
    }
}
