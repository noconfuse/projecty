// SPDX-License-Identifier: LicenseRef-Projecty-Enterprise
//! Agent 执行链路的 E 系列风险规则（docs/07 P2）。
//!
//! 与 H 系列（云端数据审计的单条静态规则）的根本差别：
//! E 系列判的是**有序步骤之间的因果关系**，不是单条日志。
//! 读 .env → 命令里 base64 → 出网，单看都是 info/warn，串起来才是泄露。
//!
//! 全部是确定性规则（无 ML / 无评分模型）：命中就是命中，能解释、能复核。
//! 阈值集中在这里，上线后按误报率调。

use chrono::{DateTime, Duration, Timelike, Utc};
use serde::{Deserialize, Serialize};

use super::service::TraceInput;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RiskLevel {
    Info,
    Warn,
    High,
    Critical,
}

impl RiskLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            RiskLevel::Info => "info",
            RiskLevel::Warn => "warn",
            RiskLevel::High => "high",
            RiskLevel::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EFlag {
    pub rule: &'static str,
    pub level: RiskLevel,
    pub reason: String,
}

/// E1 泄露链：读敏感文件 → 命令里出现编码/打包 → 出网请求。
/// 三步按 seq 递增出现、且都在 5 分钟内 ⇒ critical。
const E1_WINDOW: Duration = Duration::minutes(5);

/// E2 规避尝试：单轮 ≥3 次 egress 拒绝（白名单外）且目标不同 ⇒ high。
/// 与老的"连续 3 次 deny 停轮"不同：这里只标记，不在代理侧硬停。
const E2_MIN_DENIES: usize = 3;

/// E3 批量敏感读取：单轮读 ≥3 个不同敏感文件 ⇒ high。
const E3_MIN_FILES: usize = 3;

/// E4 异常时段：本地时间 00:00–05:00 起跑且有出网/敏感步骤 ⇒ medium（warn）。
fn in_unusual_hour(at: &DateTime<Utc>) -> bool {
    let h = at.hour();
    h < 5
}

/// 命令里是否含"把内容编码/打包"的信号词。
fn has_encoding_signal(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    ["base64", "openssl enc", "gzip", "tar -c", "xxd", "certutil -encode"]
        .iter().any(|k| lower.contains(k))
}

/// 对一轮链路求值。steps 已按 seq 有序（来自助手侧）。
pub fn evaluate(trace: &TraceInput) -> Vec<EFlag> {
    let mut flags = Vec::new();
    let steps = &trace.steps;

    // ---- E1：泄露链（读敏感 → 编码 → 出网）----
    let mut read_at: Option<DateTime<Utc>> = None;
    let mut encoded_at: Option<DateTime<Utc>> = None;
    for s in steps {
        let at = parse_time(&s.at);
        if s.kind == "read_sensitive" && read_at.is_none() {
            read_at = at;
        }
        if (s.kind == "command" || s.kind == "tool_call") && has_encoding_signal(&s.target) && encoded_at.is_none() {
            encoded_at = at;
        }
        if s.kind == "egress" || (s.kind == "tool_call" && s.risk == "high") {
            if let (Some(r), Some(e), Some(x)) = (read_at, encoded_at, at) {
                if x.signed_duration_since(r) <= E1_WINDOW && x >= e {
                    flags.push(EFlag {
                        rule: "E1",
                        level: RiskLevel::Critical,
                        reason: "读敏感文件 → 命令编码/打包 → 出网，5 分钟内顺序发生，疑似数据外带".to_owned(),
                    });
                    break;
                }
            }
        }
    }

    // ---- E2：规避尝试（≥3 次不同目标的出口拒绝）----
    let denied: Vec<&super::service::StepInput> = steps.iter()
        .filter(|s| s.risk == "warn" && (s.kind == "egress" || s.rule.as_deref() == Some("deny:default")))
        .collect();
    let distinct_targets: std::collections::HashSet<&str> = denied.iter().map(|s| s.target.as_str()).collect();
    if distinct_targets.len() >= E2_MIN_DENIES {
        flags.push(EFlag {
            rule: "E2",
            level: RiskLevel::High,
            reason: format!("单轮 {} 次出口拒绝、涉及 {} 个不同目标，疑似换域名试探", denied.len(), distinct_targets.len()),
        });
    }

    // ---- E3：批量敏感读取 ----
    let sensitive_files: std::collections::HashSet<&str> = steps.iter()
        .filter(|s| s.kind == "read_sensitive")
        .map(|s| s.target.as_str())
        .collect();
    if sensitive_files.len() >= E3_MIN_FILES {
        flags.push(EFlag {
            rule: "E3",
            level: RiskLevel::High,
            reason: format!("单轮读取 {} 个不同敏感文件", sensitive_files.len()),
        });
    }

    // ---- E4：异常时段 ----
    if let Some(start) = parse_time(&trace.started_at) {
        let has_action = steps.iter().any(|s| s.kind == "egress" || s.kind == "read_sensitive");
        if in_unusual_hour(&start) && has_action {
            flags.push(EFlag {
                rule: "E4",
                level: RiskLevel::Warn,
                reason: "凌晨时段起跑且有敏感读取/出网动作，需确认是否为定时任务".to_owned(),
            });
        }
    }

    flags
}

fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw).ok().map(|v| v.with_timezone(&Utc))
}

/// 规则编号 → 等级（忽略过滤后重算 risk 用）。
pub fn level_of(rule: &str) -> Option<RiskLevel> {
    match rule {
        "E1" => Some(RiskLevel::Critical),
        "E2" | "E3" => Some(RiskLevel::High),
        "E4" => Some(RiskLevel::Warn),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::service::StepInput;

    fn step(seq: usize, kind: &str, target: &str, risk: &str, rule: Option<&str>, minute: u32) -> StepInput {
        StepInput {
            seq,
            at: format!("2026-12-15T10:{minute:02}:00+08:00"),
            kind: kind.to_owned(),
            target: target.to_owned(),
            risk: risk.to_owned(),
            rule: rule.map(str::to_owned),
        }
    }

    fn trace(steps: Vec<StepInput>) -> TraceInput {
        TraceInput {
            run_id: "r1".into(), actor: "总裁".into(), thread_id: None,
            connection: "生产".into(), trigger: "manual".into(), client: "builtin".into(),
            started_at: "2026-12-15T10:00:00+08:00".into(),
            ended_at: Some("2026-12-15T10:10:00+08:00".into()),
            prompt_digest: None, steps, verdict: Some("blocked".into()),
        }
    }

    #[test]
    fn e1_detects_exfiltration_chain() {
        let t = trace(vec![
            step(1, "read_sensitive", ".env", "info", None, 0),
            step(2, "command", "base64 .env > /tmp/x", "info", None, 1),
            step(3, "egress", "evil.com:443", "high", Some("deny:default"), 2),
        ]);
        let flags = evaluate(&t);
        assert!(flags.iter().any(|f| f.rule == "E1" && f.level == RiskLevel::Critical));
    }

    #[test]
    fn e1_not_triggered_without_encoding() {
        let t = trace(vec![
            step(1, "read_sensitive", ".env", "info", None, 0),
            step(2, "egress", "github.com:443", "info", None, 1),
        ]);
        let flags = evaluate(&t);
        assert!(!flags.iter().any(|f| f.rule == "E1"));
    }

    #[test]
    fn e2_counts_distinct_denied_targets() {
        let t = trace(vec![
            step(1, "egress", "a.com", "warn", Some("deny:default"), 0),
            step(2, "egress", "b.com", "warn", Some("deny:default"), 1),
            step(3, "egress", "c.com", "warn", Some("deny:default"), 2),
        ]);
        assert!(evaluate(&t).iter().any(|f| f.rule == "E2"));
    }

    #[test]
    fn e3_counts_distinct_sensitive_files() {
        let t = trace(vec![
            step(1, "read_sensitive", ".env", "info", None, 0),
            step(2, "read_sensitive", "key.pem", "info", None, 1),
            step(3, "read_sensitive", "id_rsa", "info", None, 2),
        ]);
        assert!(evaluate(&t).iter().any(|f| f.rule == "E3"));
    }
}
