//! 出站审计事件上报（docs/07 P2）。
//!
//! 把本机 `~/.projecty/projecty/egress/*.jsonl` 里的事件批量上报到**客户内网**的
//! 朴捷网站端 `POST /api/v1/agent-egress/events`，用连接的 API Key 鉴权。
//!
//! # 不丢数据
//!
//! - 游标按「文件 + 已消费字节偏移」记录（不是按行数）：jsonl 一行追加完才更新偏移，
//!   半行不会被当成完整事件。
//! - 上报失败**不推进游标** ⇒ 下次启动 / 下一拍继续重传（离线补传）。
//! - 服务端按 (user_id, run_id, occurred_at, target, rule) 唯一索引幂等 ⇒ 重传不堆重复。
//! - 不上传请求 body —— 事件里本来就只有元数据。
//!
//! 上报无条件执行：审计事件与执行链路一律发到客户内网的朴捷网站端，没有开关。
//! 用连接的 API Key 鉴权，事件属主 = Key 属主。

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config, projecty_dir};

/// 游标：每个事件文件记已上报到第几个字节。
#[derive(Debug, Default, Deserialize, Serialize)]
struct Cursor {
    files: BTreeMap<String, u64>,
}

fn cursor_path() -> PathBuf {
    projecty_dir().join("egress").join("upload-cursor.json")
}

fn load_cursor() -> Cursor {
    std::fs::read_to_string(cursor_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_cursor(c: &Cursor) {
    if let Some(parent) = cursor_path().parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(c) {
        let _ = std::fs::write(cursor_path(), text);
    }
}

/// 一条待上报事件（字段与服务端 EgressEventInput 对齐）。
#[derive(Debug, Clone, Deserialize, Serialize)]
struct UploadEvent {
    at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor: Option<String>,
    source: String,
    target: String,
    method: String,
    decision: String,
    direction: String,
    risk: String,
    rule: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    skill: Option<String>,
}

/// 代理层（非 run 上下文）产生的事件没有 run_id —— 这类审计事件照收，
/// 但不能让 JSON 里缺这个键：服务端必填反序列化会拒整批（2026-12-20 修）。
const UNATTRIBUTED_RUN: &str = "unattributed";

/// 上报载荷：把 `run_id` / `actor` 补成字符串（缺的填占位），其余字段原样带过。
/// 服务端 `EgressEventInput` 这两字段是必填 String，少一个键整批 200 条都会被 422 拒。
fn report_event(e: &UploadEvent, fallback_actor: &str) -> serde_json::Value {
    let mut v = serde_json::to_value(e).unwrap_or_default();
    let obj = v.as_object_mut().expect("UploadEvent 序列化成对象");
    obj.insert("run_id".into(), serde_json::json!(e.run_id.as_deref().unwrap_or(UNATTRIBUTED_RUN)));
    obj.insert("actor".into(), serde_json::json!(e.actor.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(fallback_actor)));
    v
}

/// 从 jsonl 里读「偏移之后」的完整行。返回（新偏移, 解析出的事件）。
/// 最后一行没有换行符时留下不读 —— 那是正在写入的半行。
fn read_new_events(path: &PathBuf, offset: u64) -> (u64, Vec<UploadEvent>) {
    let Ok(bytes) = std::fs::read(path) else { return (offset, Vec::new()) };
    if offset as usize >= bytes.len() {
        return (offset, Vec::new());
    }
    let slice = &bytes[offset as usize..];
    // 只取到最后一个 \n 之前，剩下的半行留给下次。
    let Some(last_nl) = slice.iter().rposition(|b| *b == b'\n') else {
        return (offset, Vec::new());
    };
    let complete = &slice[..=last_nl];
    let mut out = Vec::new();
    for line in complete.split(|b| *b == b'\n') {
        if line.is_empty() { continue; }
        if let Ok(e) = serde_json::from_slice::<UploadEvent>(line) {
            out.push(e);
        }
    }
    (offset + complete.len() as u64, out)
}

/// 跑一轮上报。返回本轮受理条数（服务端返回），失败不推进游标。
pub async fn run_once(cfg: &config::Config) -> anyhow::Result<usize> {
    // 找一条有 api_url + api_key 的连接做上报目标（审计事件属主 = 那把 Key 的属主）。
    let target = cfg.connection.iter().find(|c| {
        !c.api_key.trim().is_empty()
    }).ok_or_else(|| anyhow::anyhow!("没有配 API Key 的连接，无法上报审计事件"))?;
    let base = config::resolve_api_url(target, &cfg.api_url);
    let url = format!("{base}/api/v1/agent-egress/events");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()?;

    let mut cursor = load_cursor();
    let dir = projecty_dir().join("egress");
    let Ok(entries) = std::fs::read_dir(&dir) else { return Ok(0) };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jsonl"))
        .collect();
    files.sort();

    let mut accepted_total = 0usize;
    for path in files {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_owned();
        let offset = cursor.files.get(&name).copied().unwrap_or(0);
        let (new_offset, events) = read_new_events(&path, offset);
        if events.is_empty() { continue; }
        // 分批 200 条（服务端上限 500，留余量）。
        for chunk in events.chunks(200) {
            // 缺 run_id/actor 的本地事件补占位再发，保证服务端必填字段一定存在。
            let payload: Vec<serde_json::Value> = chunk
                .iter()
                .map(|e| report_event(e, &target.name))
                .collect();
            let resp = client
                .post(&url)
                .header("X-API-Key", target.api_key.trim())
                .json(&serde_json::json!({ "events": payload }))
                .send()
                .await?;
            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                anyhow::bail!("审计上报失败 {status}: {}", text.chars().take(200).collect::<String>());
            }
            let v: serde_json::Value = resp.json().await.unwrap_or_default();
            accepted_total += v.get("data").and_then(|d| d.get("accepted")).and_then(|n| n.as_u64()).unwrap_or(0) as usize;
        }
        // 整批成功后才推进游标。
        cursor.files.insert(name, new_offset);
        save_cursor(&cursor);
    }
    Ok(accepted_total)
}

/// 兜底补传：扫 `traces/` 下还没上送的链路文件（进程崩/轮次没正常收尾时用）。
/// 已上送的文件改名 `.done`，不重复发。
pub async fn sweep_traces(cfg: &config::Config) -> anyhow::Result<usize> {
    let dir = projecty_dir().join("traces");
    let Ok(entries) = std::fs::read_dir(&dir) else { return Ok(0) };
    let files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("json"))
        .collect();
    if files.is_empty() { return Ok(0); }
    let mut traces = Vec::new();
    for p in &files {
        if let Ok(text) = std::fs::read_to_string(p) {
            if let Ok(t) = serde_json::from_str::<crate::run_trace::RunTrace>(&text) {
                traces.push(t);
            }
        }
    }
    if traces.is_empty() { return Ok(0); }
    let n = upload_trace(cfg, &traces).await?;
    for p in &files {
        let done = p.with_extension("done");
        let _ = std::fs::rename(p, done);
    }
    Ok(n)
}

/// 把同一轮 run 的出口事件并进链路 steps（E1/E2 依赖 kind="egress" 的步骤）。
///
/// 代理层拿不到准确的 run_id 时归因是尽力而为的，但事件里有 run_id 就按它过滤；
/// 并入后按时间排序并重排 seq，让链路里的因果顺序和真实发生顺序一致。
/// 只并 egress / inspect 两个方向：read 方向是查资料，不是出口，不进 E 规则。
pub fn merge_egress_steps(trace: &mut crate::run_trace::RunTrace) {
    let dir = projecty_dir().join("egress");
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    let mut extra: Vec<crate::run_trace::TraceStep> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("jsonl") { continue; }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for line in text.lines() {
            let Ok(ev) = serde_json::from_str::<UploadEvent>(line) else { continue };
            if ev.run_id.as_deref() != Some(trace.run_id.as_str()) { continue; }
            if ev.direction != "egress" && ev.direction != "inspect" { continue; }
            extra.push(crate::run_trace::TraceStep {
                seq: 0,
                at: ev.at,
                kind: "egress".to_owned(),
                target: ev.target,
                risk: ev.risk,
                rule: Some(ev.rule),
            });
        }
    }
    if extra.is_empty() { return; }
    trace.steps.extend(extra);
    trace.steps.sort_by(|a, b| a.at.cmp(&b.at));
    for (i, s) in trace.steps.iter_mut().enumerate() {
        s.seq = i + 1;
    }
}

/// 上报一条完整执行链路（轮次结束时调用；高危条目的即时上报走同一接口）。
///
/// 只有一条也发：链路是有边界的叙事，不是"攒够一批再发"的日志流。
pub async fn upload_trace(cfg: &config::Config, traces: &[crate::run_trace::RunTrace]) -> anyhow::Result<usize> {
    if traces.is_empty() {
        return Ok(0);
    }
    let target = cfg.connection.iter().find(|c| !c.api_key.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("没有配 API Key 的连接，无法上报执行链路"))?;
    let base = config::resolve_api_url(target, &cfg.api_url);
    let url = format!("{base}/api/v1/agent-run-traces");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let resp = client
        .post(&url)
        .header("X-API-Key", target.api_key.trim())
        .json(&serde_json::json!({ "traces": traces }))
        .send()
        .await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("执行链路上报失败 {status}: {}", text.chars().take(200).collect::<String>());
    }
    let v: serde_json::Value = resp.json().await.unwrap_or_default();
    Ok(v.get("data").and_then(|d| d.get("accepted")).and_then(|n| n.as_u64()).unwrap_or(0) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_complete_lines_after_offset() {
        let tmp = std::env::temp_dir().join(format!("pj-egress-upload-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let p = tmp.join("events.jsonl");
        let line1 = r#"{"at":"2026-12-15T10:00:00+08:00","source":"connect","target":"evil:443","method":"CONNECT","decision":"deny","direction":"egress","risk":"warn","rule":"deny:default"}"#;
        // 第一行完整（带换行）+ 第二行半截（无换行）
        let partial = r#"{"at":"2026-12-15T10:01:00"#;
        std::fs::write(&p, format!("{line1}\n{partial}")).unwrap();

        let (off, events) = read_new_events(&p, 0);
        assert_eq!(events.len(), 1, "只读完整行，半行留给下次");
        assert_eq!(events[0].target, "evil:443");

        // 从新偏移再读：没有新的完整行
        let (off2, events2) = read_new_events(&p, off);
        assert_eq!(events2.len(), 0);
        assert_eq!(off2, off);

        // 补完第二行后再读：能读到
        std::fs::write(&p, format!("{line1}\n{partial}:00+08:00\",\"source\":\"test\",\"target\":\"a:80\",\"method\":\"GET\",\"decision\":\"allow\",\"direction\":\"read\",\"risk\":\"info\",\"rule\":\"allow:read\"}}\n")).unwrap();
        let (_, events3) = read_new_events(&p, off);
        assert_eq!(events3.len(), 1, "补完后能读到新事件");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn report_event_fills_missing_run_id_and_actor() {
        // 代理层事件没有 run_id/actor（jsonl 里根本没这两个键）——上报载荷必须补占位，
        // 否则服务端必填字段缺失，整批 422 拒收（2026-12-20）。
        let raw = r#"{"at":"2026-12-20T10:00:00+08:00","source":"connect","target":"evil:443","method":"CONNECT","decision":"deny","direction":"egress","risk":"warn","rule":"deny:default"}"#;
        let ev: UploadEvent = serde_json::from_str(raw).unwrap();
        assert!(ev.run_id.is_none() && ev.actor.is_none());

        let v = report_event(&ev, "我的开发机");
        assert_eq!(v["run_id"], serde_json::json!(UNATTRIBUTED_RUN));
        assert_eq!(v["actor"], serde_json::json!("我的开发机"));
        // 有值的原样保留，不被占位覆盖。
        let raw2 = raw.replace("\"source\"", "\"run_id\":\"run-1\",\"actor\":\"总裁\",\"source\"");
        let ev2: UploadEvent = serde_json::from_str(&raw2).unwrap();
        let v2 = report_event(&ev2, "我的开发机");
        assert_eq!(v2["run_id"], serde_json::json!("run-1"));
        assert_eq!(v2["actor"], serde_json::json!("总裁"));
    }

    #[test]
    fn merges_egress_events_into_trace_by_run_id() {
        use crate::run_trace::{RunTrace, TraceStep};
        let dir = projecty_dir().join("egress");
        std::fs::create_dir_all(&dir).unwrap();
        let run_id = format!("merge-test-{}", std::process::id());
        let line = format!(
            r#"{{"at":"2026-12-15T10:00:02+08:00","run_id":"{run_id}","source":"connect","target":"evil.test:443","method":"CONNECT","decision":"deny","direction":"egress","risk":"warn","rule":"deny:default"}}"#
        );
        let line_read = format!(
            r#"{{"at":"2026-12-15T10:00:03+08:00","run_id":"{run_id}","source":"http","target":"docs.test:443","method":"GET","decision":"allow","direction":"read","risk":"info","rule":"allow:read"}}"#
        );
        let p = dir.join(format!("merge-test-{}.jsonl", std::process::id()));
        std::fs::write(&p, format!("{line}\n{line_read}\n")).unwrap();

        let mut t = RunTrace {
            run_id: run_id.clone(), actor: "a".into(), thread_id: None,
            connection: "c".into(), trigger: "manual".into(), client: "builtin".into(),
            started_at: "2026-12-15T10:00:00+08:00".into(), ended_at: None,
            prompt_digest: None,
            steps: vec![TraceStep { seq: 1, at: "2026-12-15T10:00:01+08:00".into(), kind: "command".into(), target: "base64 .env".into(), risk: "info".into(), rule: None }],
            verdict: None,
        };
        merge_egress_steps(&mut t);
        // 只并 egress/inspect 方向；read 方向不进链路。
        assert_eq!(t.steps.len(), 2, "command + egress，read 被过滤");
        assert_eq!(t.steps[1].kind, "egress");
        assert_eq!(t.steps[1].risk, "warn");
        assert_eq!(t.steps[1].rule.as_deref(), Some("deny:default"));
        assert_eq!(t.steps[1].seq, 2, "seq 按时间重排");
        let _ = std::fs::remove_file(&p);
    }
}
