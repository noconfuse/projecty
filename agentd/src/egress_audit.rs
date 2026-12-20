//! 出站审计事件落盘（docs/07 §8）。
//!
//! 落 `~/.projecty/projecty/egress/<YYYY-MM-DD>.jsonl`，一行一个事件。
//! 只落**元数据**（目标、决定、规则），不落请求 body —— 避免审计本身成为泄露源。
//! 哈希链与网站端集中收集是 P2，本期只落本地。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::{egress::Target, projecty_dir};

/// 一条出站审计事件。字段与 docs/07 §8 对齐。
#[derive(Debug, Clone, Serialize)]
pub struct EgressEvent {
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub source: String,
    pub target: String,
    pub method: String,
    pub decision: String,
    pub rule: String,
    /// 方向：`read`（读资料）/ `egress`（往外发）/ `inspect`（工具层明文检测命中）。
    /// 用于网页端区分「查资料」和「可能泄露」，是风险评估的输入之一。
    pub direction: String,
    /// 风险等级：`info` / `warn` / `high`。不是编造的指标，是按 rule 直接映射的标签。
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill: Option<String>,
}

/// 当前执行的上下文（run_id / actor / source / skill），由 runner 在起跑时设置。
/// 代理进程内是全局单飞（tokio 任务），用 Mutex 保护即可。
static CONTEXT: Mutex<Option<ExecContext>> = Mutex::new(None);

#[derive(Debug, Clone, Default)]
pub struct ExecContext {
    pub run_id: Option<String>,
    pub actor: Option<String>,
    pub source: Option<String>,
    pub skill: Option<String>,
}

pub fn set_context(ctx: ExecContext) {
    if let Ok(mut g) = CONTEXT.lock() {
        *g = Some(ctx);
    }
}

pub fn clear_context() {
    if let Ok(mut g) = CONTEXT.lock() {
        *g = None;
    }
}

/// 整轮中断回调。runner 在启动时注册一个「按 run_id 停 run」的闭包，
/// 代理/工具层命中高危规则时调它 —— 这样 egress 模块不直接依赖 runner / Status，
/// 避免环形依赖（runner 会调 assistant，assistant 会调 egress_audit）。
type CancelFn = dyn Fn(&str, &str) + Send + Sync;
static CANCEL: OnceLock<Box<CancelFn>> = OnceLock::new();

pub fn register_canceller(f: impl Fn(&str, &str) + Send + Sync + 'static) {
    let _ = CANCEL.set(Box::new(f));
}

/// 高危命中：断连接之外把整轮停掉（docs/07 §7）。
pub fn cancel_run(reason: &str) {
    let ctx = CONTEXT.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
    if let (Some(run_id), Some(f)) = (ctx.run_id, CANCEL.get()) {
        f(&run_id, reason);
    }
}

use std::sync::OnceLock;

/// 按 rule 映射风险标签（纯函数，网页端风险规则的输入之一）。
fn risk_of(rule: &str, allowed: bool) -> &'static str {
    if rule.contains("sensitive") {
        "high"
    } else if !allowed {
        "warn"
    } else {
        "info"
    }
}

/// 从代理侧记一条事件。
pub fn record(target: &Target, method: &str, allowed: bool, rule: &str, source_hint: &str) {
    record_at(&record_dir(), target, method, allowed, rule, source_hint);
}

fn record_at(dir: &Path, target: &Target, method: &str, allowed: bool, rule: &str, source_hint: &str) {
    let ctx = CONTEXT.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
    let direction = if method == "GET" || method == "HEAD" { "read" } else { "egress" };
    let event = EgressEvent {
        at: chrono::Local::now().to_rfc3339(),
        run_id: ctx.run_id,
        actor: ctx.actor,
        source: ctx.source.unwrap_or_else(|| source_hint.to_owned()),
        target: format!("{}:{}", target.host, target.port),
        method: method.to_owned(),
        decision: if allowed { "allow" } else { "deny" }.to_owned(),
        direction: direction.to_owned(),
        risk: risk_of(rule, allowed).to_owned(),
        rule: rule.to_owned(),
        skill: ctx.skill,
    };
    append_at(dir, &event);
}

/// 工具层明文检测命中时记一条（没有网络目标，target 用描述串）。
pub fn record_hit(source: &str, rule: &str, target_desc: &str) {
    record_hit_at(&record_dir(), source, rule, target_desc);
}

fn record_hit_at(dir: &Path, source: &str, rule: &str, target_desc: &str) {
    let ctx = CONTEXT.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
    let event = EgressEvent {
        at: chrono::Local::now().to_rfc3339(),
        run_id: ctx.run_id,
        actor: ctx.actor,
        source: source.to_owned(),
        target: target_desc.to_owned(),
        method: "inspect".to_owned(),
        decision: "deny".to_owned(),
        direction: "inspect".to_owned(),
        risk: risk_of(rule, false).to_owned(),
        rule: rule.to_owned(),
        skill: ctx.skill,
    };
    append_at(dir, &event);
}

/// 带目录参数的内部实现族：公共入口传 `projecty_dir()/egress`，
/// 测试传独立临时目录，避免同进程并行测试共读同一份 jsonl 互相串味。
fn record_dir() -> PathBuf {
    projecty_dir().join("egress")
}

fn append_at(dir: &Path, event: &EgressEvent) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let path: PathBuf = dir.join(format!("{date}.jsonl"));
    let line = match serde_json::to_string(event) {
        Ok(v) => v,
        Err(_) => return,
    };
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// 本地统计：读 egress/*.jsonl 真实聚合，不写死任何指标。
///
/// 这些数字是**从实际落盘的事件里数出来的**，不是估算。没有事件就是 0 ——
/// 界面显示 0 比编一个漂亮的百分比诚实。
#[derive(Debug, Default, Serialize)]
pub struct EgressStats {
    pub total: usize,
    pub allow: usize,
    pub deny: usize,
    pub high_risk: usize,
    /// 按 rule 计数（deny:default / deny:sensitive-fingerprint / allow:read…）。
    pub by_rule: std::collections::BTreeMap<String, usize>,
    /// 按方向计数（read / egress / inspect）。
    pub by_direction: std::collections::BTreeMap<String, usize>,
    /// 当前内存里登记的敏感片段数（不是拦截数，是「读过的敏感值」数）。
    pub fingerprint_fragments: usize,
}

/// 从磁盘事件文件聚合统计（只读，不改文件）。
pub fn stats() -> EgressStats {
    stats_at(&record_dir())
}

fn stats_at(dir: &Path) -> EgressStats {
    let mut out = EgressStats {
        fingerprint_fragments: crate::sensitive::fingerprint::fragment_count(),
        ..Default::default()
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("jsonl") { continue; }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            out.total += 1;
            let decision = v.get("decision").and_then(|x| x.as_str()).unwrap_or("");
            match decision {
                "allow" => out.allow += 1,
                "deny" => out.deny += 1,
                _ => {}
            }
            if v.get("risk").and_then(|x| x.as_str()) == Some("high") {
                out.high_risk += 1;
            }
            if let Some(rule) = v.get("rule").and_then(|x| x.as_str()) {
                *out.by_rule.entry(rule.to_owned()).or_insert(0) += 1;
            }
            if let Some(d) = v.get("direction").and_then(|x| x.as_str()) {
                *out.by_direction.entry(d.to_owned()).or_insert(0) += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_serializes_without_body() {
        let e = EgressEvent {
            at: "2026-12-15T11:20:00+08:00".into(),
            run_id: Some("e931".into()),
            actor: Some("总裁".into()),
            source: "acp:codex".into(),
            target: "api.github.com:443".into(),
            method: "CONNECT".into(),
            decision: "deny".into(),
            direction: "egress".into(),
            risk: "warn".into(),
            rule: "deny:default".into(),
            skill: Some("web-research".into()),
        };
        let s = serde_json::to_string(&e).unwrap();
        assert!(s.contains("\"run_id\":\"e931\""));
        assert!(s.contains("\"decision\":\"deny\""));
        assert!(!s.contains("body"));
    }

    #[test]
    fn stats_count_real_events_written_to_disk() {
        use crate::egress::Target;

        // 独立临时目录：同进程并行测试各自写自己的 jsonl，不再串味（CI 曾实测 6 vs 4）。
        let dir = std::env::temp_dir().join(format!("pj-egress-audit-stats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let audit: &Path = &dir;

        // 写 4 条真实事件到隔离目录。
        let t = Target { host: "evil.test".into(), port: 443, ip: None };
        record_at(audit, &t, "CONNECT", false, "deny:default", "test");
        record_at(audit, &t, "POST", false, "deny:default", "test");
        record_at(audit, &t, "GET", true, "allow:read", "test");
        record_hit_at(audit, "test", "deny:sensitive-fingerprint", "test hit");

        let s = stats_at(audit);
        // 断言的是「写进去的事件被真实数出来了」，数字来自事件本身。
        assert_eq!(s.total, 4, "写了 4 条真实事件");
        assert_eq!(s.deny, 3, "3 条 deny");
        assert_eq!(s.allow, 1, "1 条 allow");
        assert_eq!(s.high_risk, 1, "1 条高危（敏感指纹）");
        assert_eq!(s.by_direction.get("read").copied(), Some(1));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
