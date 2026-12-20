// SPDX-License-Identifier: LicenseRef-Projecty-Enterprise
use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, Set,
};
use uuid::Uuid;

use projecty_entity::agent_egress_events::{ActiveModel, Entity, Model};

/// 一条上报事件。字段与助手侧 `egress_audit::EgressEvent` 一一对应。
///
/// ⚠️ `run_id` / `actor` 必须容忍缺失：代理层（egress proxy）拿不到 run 上下文时，
/// 助手侧事件里这两个字段是 `None` 且 `skip_serializing_if`，JSON 里根本没有这两个键。
/// 若这里用必填 `String`，axum 反序列化**整批**时只要有一条缺字段就 422 拒掉全部
/// ⇒ 客户端游标不推进 ⇒ 同一批永远重传 ⇒ 网页端一条出站记录都看不到（2026-12-20 修）。
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct EgressEventInput {
    pub at: String,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub actor: String,
    pub source: String,
    pub target: String,
    pub method: String,
    pub decision: String,
    pub direction: String,
    pub risk: String,
    pub rule: String,
    pub skill: Option<String>,
}

/// ISO-8601（带时区）→ DateTime<Utc>。解析不出来返回 None，跳过该条而不是整批拒。
fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|v| v.with_timezone(&Utc))
}

/// 批量落库。返回成功写入条数。
///
/// 逐条写、逐条容错：一条坏数据（时间格式错 / 缺字段）不该让整批重传。
/// 重复上报靠客户端传的 `id` 幂等（见 handler 里生成的确定性 uuid）。
pub async fn ingest(
    db: &DatabaseConnection,
    user_id: Uuid,
    api_key_id: Option<Uuid>,
    events: Vec<EgressEventInput>,
) -> Result<usize, DbErr> {
    let now = Utc::now();
    let mut active: Vec<ActiveModel> = Vec::with_capacity(events.len());
    for e in events {
        let Some(occurred_at) = parse_time(&e.at) else {
            tracing::warn!(at = %e.at, "agent egress 事件时间格式不对，跳过");
            continue;
        };
        // id 用 v7（时间有序）。幂等靠数据库唯一索引 uq_agent_egress_dedupe
        // + 下面的 insert_or_ignore，不是靠 id 确定性生成。
        let id = Uuid::now_v7();
        let am = ActiveModel {
            id: Set(id),
            user_id: Set(user_id),
            api_key_id: Set(api_key_id),
            run_id: Set(e.run_id),
            actor: Set(e.actor),
            source: Set(e.source),
            target: Set(e.target),
            method: Set(e.method),
            decision: Set(e.decision),
            direction: Set(e.direction),
            risk: Set(e.risk),
            rule: Set(e.rule),
            skill: Set(e.skill),
            occurred_at: Set(occurred_at),
            created_at: Set(now),
        };
        active.push(am);
    }
    if active.is_empty() {
        return Ok(0);
    }
    let count = active.len();
    Entity::insert_many(active)
        .on_conflict_do_nothing_on([
            projecty_entity::agent_egress_events::Column::UserId,
            projecty_entity::agent_egress_events::Column::RunId,
            projecty_entity::agent_egress_events::Column::OccurredAt,
            projecty_entity::agent_egress_events::Column::Target,
            projecty_entity::agent_egress_events::Column::Rule,
        ])
        .exec(db)
        .await?;
    // 返回"受理条数"（通过校验并交给 DB 的条数）。
    // 唯一索引会静默跳过重复上报，SeaORM 的 InsertManyResult 不给精确行数，
    // 所以这里不谎称 inserted —— handler 的字段叫 accepted。
    Ok(count)
}

/// 查询过滤条件（由 handler 从 query string 构造）。
#[derive(Debug, Default)]
pub struct ListFilter {
    pub user_id: Option<Uuid>,
    pub risk: Option<String>,
    pub run_id: Option<String>,
    pub limit: u64,
}

/// 审计查询：按时间倒序，超管可看全部或按员工筛。
pub async fn list(db: &DatabaseConnection, f: ListFilter) -> Result<Vec<Model>, DbErr> {
    let mut q = Entity::find();
    if let Some(uid) = f.user_id {
        q = q.filter(projecty_entity::agent_egress_events::Column::UserId.eq(uid));
    }
    if let Some(risk) = &f.risk {
        q = q.filter(projecty_entity::agent_egress_events::Column::Risk.eq(risk));
    }
    if let Some(run) = &f.run_id {
        q = q.filter(projecty_entity::agent_egress_events::Column::RunId.eq(run));
    }
    q.order_by_desc(projecty_entity::agent_egress_events::Column::OccurredAt)
        .limit(f.limit.clamp(1, 500))
        .all(db)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agent_timestamps() {
        assert!(parse_time("2026-12-15T10:00:00+08:00").is_some());
        assert!(parse_time("2026-12-15T02:00:00Z").is_some());
        // 坏格式返回 None → ingest 跳过该条，不整批失败
        assert!(parse_time("not-a-time").is_none());
        assert!(parse_time("").is_none());
    }
}

// ── 执行链路（RunTrace）上报与查询 ───────────────────────────────────

/// 链路里的一步（与助手侧 TraceStep 字段一致）。
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct StepInput {
    pub seq: usize,
    pub at: String,
    pub kind: String,
    pub target: String,
    pub risk: String,
    pub rule: Option<String>,
}

/// 一轮执行链路（与助手侧 RunTrace 字段一致）。
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct TraceInput {
    pub run_id: String,
    pub actor: String,
    pub thread_id: Option<String>,
    pub connection: String,
    pub trigger: String,
    pub client: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub prompt_digest: Option<String>,
    pub steps: Vec<StepInput>,
    pub verdict: Option<String>,
}

/// 落一条链路：先跑 E 系列规则，再把摘要 + 完整 JSON 一起存。
/// 幂等靠 run_id 唯一索引（重传直接 do_nothing）。
pub async fn ingest_trace(
    db: &DatabaseConnection,
    user_id: Uuid,
    api_key_id: Option<Uuid>,
    mut t: TraceInput,
) -> Result<bool, DbErr> {
    // 脱敏在入库前做：库里不存明文，规则也基于打码后的数据跑
    // （关键词保留，E1 仍能命中；见 redact.rs 测试）。
    for s in &mut t.steps {
        s.target = super::redact::redact(&s.target);
    }
    let flags = super::rules::evaluate(&t);
    let risk = flags.iter().map(|f| f.level).max()
        .unwrap_or(super::rules::RiskLevel::Info);
    let flag_names = flags.iter().map(|f| f.rule).collect::<Vec<_>>().join(",");
    let started = parse_time(&t.started_at).unwrap_or_else(Utc::now);
    let ended = t.ended_at.as_deref().and_then(parse_time);
    let trace_json = serde_json::to_value(&t).unwrap_or(serde_json::Value::Null);

    let am = projecty_entity::agent_run_traces::ActiveModel {
        id: Set(Uuid::now_v7()),
        user_id: Set(user_id),
        api_key_id: Set(api_key_id),
        run_id: Set(t.run_id),
        actor: Set(t.actor),
        connection: Set(t.connection),
        trigger: Set(t.trigger),
        client: Set(t.client),
        verdict: Set(t.verdict.unwrap_or_else(|| "unknown".to_owned())),
        risk: Set(risk.as_str().to_owned()),
        flags: Set(flag_names),
        step_count: Set(t.steps.len() as i32),
        trace: Set(Some(trace_json)),
        started_at: Set(started),
        ended_at: Set(ended),
        created_at: Set(Utc::now()),
    };
    // on_conflict 按 run_id 幂等：重复上报不覆盖已审过的结论。
    let result = projecty_entity::agent_run_traces::Entity::insert(am)
        .on_conflict_do_nothing_on([projecty_entity::agent_run_traces::Column::RunId])
        .exec(db)
        .await?;
    Ok(matches!(result, sea_orm::TryInsertResult::Inserted(_)))
}

/// 按「规则忽略」过滤链路命中的 E 规则，并重算 risk（与 H 系列读时过滤同口径）。
/// 链路没有 project_id ⇒ 只认全局忽略。
pub fn apply_ignores(row: &mut projecty_entity::agent_run_traces::Model, ignores: &super::super::audit::rule_ignores::IgnoreSet) {
    if row.flags.is_empty() {
        return;
    }
    let kept: Vec<String> = row
        .flags
        .split(',')
        .filter(|r| !r.is_empty() && !ignores.is_ignored(r, None))
        .map(str::to_owned)
        .collect();
    row.risk = kept
        .iter()
        .filter_map(|r| super::rules::level_of(r))
        .max()
        .map(|l| l.as_str().to_owned())
        .unwrap_or_else(|| "info".to_owned());
    row.flags = kept.join(",");
}

/// 链路查询过滤。
#[derive(Debug, Default)]
pub struct TraceFilter {
    pub user_id: Option<Uuid>,
    pub risk: Option<String>,
    pub limit: u64,
}

/// 列表只取摘要，不拉 trace JSON（详情按 id 单独取）。
pub async fn list_traces(
    db: &DatabaseConnection,
    f: TraceFilter,
) -> Result<Vec<projecty_entity::agent_run_traces::Model>, DbErr> {
    use sea_orm::{QueryOrder, QuerySelect};
    let mut q = projecty_entity::agent_run_traces::Entity::find();
    if let Some(uid) = f.user_id {
        q = q.filter(projecty_entity::agent_run_traces::Column::UserId.eq(uid));
    }
    if let Some(r) = &f.risk {
        q = q.filter(projecty_entity::agent_run_traces::Column::Risk.eq(r));
    }
    let mut rows = q
        .order_by_desc(projecty_entity::agent_run_traces::Column::StartedAt)
        .limit(f.limit.clamp(1, 200))
        .all(db)
        .await?;
    // 列表不带 steps JSON（可能很大），详情按 run_id 单独取。
    for row in &mut rows {
        row.trace = None;
    }
    Ok(rows)
}

// ── Agent 级风险聚合（docs/07 P2）：按 user_id 汇总 E 命中，规则映射不评分 ──

/// 一个 Agent（= 一个员工的凭证属主）在时间窗内的风险汇总。
#[derive(Debug, Clone, serde::Serialize)]
pub struct AgentRiskRow {
    pub user_id: Uuid,
    pub display_name: String,
    /// 规则映射：有 E1 → critical；有 E2/E3 → high；只有 E4 → warn；无 → info。
    pub level: String,
    pub e1: i64,
    pub e2: i64,
    pub e3: i64,
    pub e4: i64,
    /// 出站被拒次数（agent_egress_events.decision = deny）。
    pub denied: i64,
    /// 时间窗内链路总数。
    pub trace_count: i64,
    pub last_seen: Option<chrono::DateTime<Utc>>,
}

/// 等级映射：规则命中 → 等级。不做加权评分（分数没法解释、没法复核）。
pub fn agent_level(e1: i64, e2: i64, e3: i64, e4: i64) -> &'static str {
    if e1 > 0 { "critical" } else if e2 > 0 || e3 > 0 { "high" } else if e4 > 0 { "warn" } else { "info" }
}

/// 按 user_id 聚合近 `days` 天的风险。`only_user = Some(uid)` 只看该用户（非超管只能看自己）。
pub async fn agent_risk_summary(
    db: &DatabaseConnection,
    days: i64,
    only_user: Option<Uuid>,
) -> Result<Vec<AgentRiskRow>, DbErr> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
    use projecty_entity::agent_egress_events as ev;
    use projecty_entity::agent_run_traces as tr;

    let since = Utc::now() - chrono::Duration::days(days.clamp(1, 90));
    let ignores = crate::modules::audit::rule_ignores::load_ignores(db).await.unwrap_or_default();

    // 1) 链路：取 (user_id, flags, started_at)，在 Rust 里按规则计数（量小）。
    let mut tq = tr::Entity::find()
        .filter(tr::Column::StartedAt.gte(since))
        .select_only()
        .column(tr::Column::UserId)
        .column(tr::Column::Flags)
        .column(tr::Column::StartedAt);
    if let Some(uid) = only_user {
        tq = tq.filter(tr::Column::UserId.eq(uid));
    }
    let traces: Vec<(Uuid, String, chrono::DateTime<Utc>)> = tq.into_tuple().all(db).await?;

    struct Acc { e1: i64, e2: i64, e3: i64, e4: i64, denied: i64, traces: i64, last: Option<chrono::DateTime<Utc>> }
    let mut map: std::collections::HashMap<Uuid, Acc> = std::collections::HashMap::new();
    for (uid, flags, started) in &traces {
        let a = map.entry(*uid).or_insert(Acc { e1: 0, e2: 0, e3: 0, e4: 0, denied: 0, traces: 0, last: None });
        a.traces += 1;
        if a.last.is_none_or(|l| *started > l) { a.last = Some(*started); }
        for r in flags.split(',') {
            if r.is_empty() || ignores.is_ignored(r, None) { continue; }
            match r { "E1" => a.e1 += 1, "E2" => a.e2 += 1, "E3" => a.e3 += 1, "E4" => a.e4 += 1, _ => {} }
        }
    }

    // 2) 出站被拒次数：按 user_id 计数。
    let mut eq = ev::Entity::find()
        .filter(ev::Column::Decision.eq("deny"))
        .filter(ev::Column::OccurredAt.gte(since))
        .select_only()
        .column(ev::Column::UserId);
    if let Some(uid) = only_user {
        eq = eq.filter(ev::Column::UserId.eq(uid));
    }
    let denied_users: Vec<Uuid> = eq.into_tuple().all(db).await?;
    for uid in denied_users {
        let a = map.entry(uid).or_insert(Acc { e1: 0, e2: 0, e3: 0, e4: 0, denied: 0, traces: 0, last: None });
        a.denied += 1;
    }

    // 3) 显示名。
    let ids: Vec<Uuid> = map.keys().copied().collect();
    let names: std::collections::HashMap<Uuid, String> = if ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        projecty_entity::users::Entity::find()
            .filter(projecty_entity::users::Column::Id.is_in(ids))
            .all(db)
            .await?
            .into_iter()
            .map(|u| (u.id, if u.display_name.is_empty() { u.account } else { u.display_name }))
            .collect()
    };

    let mut rows: Vec<AgentRiskRow> = map
        .into_iter()
        .map(|(uid, a)| AgentRiskRow {
            user_id: uid,
            display_name: names.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
            level: agent_level(a.e1, a.e2, a.e3, a.e4).to_owned(),
            e1: a.e1, e2: a.e2, e3: a.e3, e4: a.e4,
            denied: a.denied, trace_count: a.traces, last_seen: a.last,
        })
        .collect();
    // 等级降序（critical > high > warn > info），同级按命中数降序。
    let rank = |l: &str| match l { "critical" => 4, "high" => 3, "warn" => 2, _ => 1 };
    rows.sort_by(|a, b| {
        rank(&b.level).cmp(&rank(&a.level))
            .then((b.e1 + b.e2 + b.e3 + b.e4).cmp(&(a.e1 + a.e2 + a.e3 + a.e4)))
            .then(b.denied.cmp(&a.denied))
    });
    Ok(rows)
}

// ── 处置台：按 Key + Agent 类型聚合风险（管理者视角）─────────────────

/// 一条证据：命中过规则的某轮链路，管理者点开看具体步骤。
#[derive(Debug, Clone, serde::Serialize)]
pub struct RiskEvidence {
    pub run_id: String,
    pub flags: String,
    pub risk: String,
    pub started_at: DateTime<Utc>,
    pub verdict: String,
}

/// 处置台的一行 = 一把 Key 在一个 Agent 类型下的风险汇总。
///
/// 与 `AgentRiskRow`（按人）的区别：这里按 (key_id, client) 分组，
/// 因为管理者要处置的是 Key、要识别的是「哪类 Agent 容易出事」。
#[derive(Debug, Clone, serde::Serialize)]
pub struct KeyRiskRow {
    pub key_id: Option<Uuid>,
    pub key_name: String,
    pub key_prefix: String,
    pub key_revoked: bool,
    pub user_id: Uuid,
    pub owner_name: String,
    /// builtin / acp:codex / acp:cursor …
    pub client: String,
    pub trigger: String,
    pub connection: String,
    pub level: String,
    pub e1: i64,
    pub e2: i64,
    pub e3: i64,
    pub e4: i64,
    pub denied: i64,
    pub trace_count: i64,
    pub last_seen: Option<DateTime<Utc>>,
    /// 规则命中原因（去重、中文），告诉管理者「为什么有风险」。
    pub reasons: Vec<String>,
    /// 命中过规则的链路（最多 5 条，供点开看证据）。
    pub evidence: Vec<RiskEvidence>,
}

/// E 规则命中 → 中文原因。与 rules.rs 的 EFlag.reason 同源，落库时只存了 rule 名，
/// 这里按名映射回文案（可解释、不调模型）。
pub fn reason_of(rule: &str) -> &'static str {
    match rule {
        "E1" => "读敏感文件 → 命令编码/打包 → 出网，疑似数据外带",
        "E2" => "单轮多次出网被拒，疑似绕过白名单",
        "E3" => "单轮批量读取多个敏感文件",
        "E4" => "异常时段起跑且有出网/敏感步骤",
        _ => "命中风险规则",
    }
}

/// 处置台聚合。按 (api_key_id, client) 分组；key_id 为 None 的历史行归到一组，
/// 标成「历史数据（无 Key 信息）」、不可处置。
pub async fn key_risk_summary(
    db: &DatabaseConnection,
    days: i64,
    only_user: Option<Uuid>,
) -> Result<Vec<KeyRiskRow>, DbErr> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    use projecty_entity::agent_egress_events as ev;
    use projecty_entity::agent_run_traces as tr;

    let since = Utc::now() - chrono::Duration::days(days.clamp(1, 90));
    let ignores = crate::modules::audit::rule_ignores::load_ignores(db).await.unwrap_or_default();

    // 1) 拉时间窗内的链路（含 key / agent 维度）。
    let mut tq = tr::Entity::find().filter(tr::Column::StartedAt.gte(since));
    if let Some(uid) = only_user {
        tq = tq.filter(tr::Column::UserId.eq(uid));
    }
    let traces = tq.all(db).await?;

    // 分组键：(key_id, client)。None key 用 nil 归组。
    #[derive(Hash, Eq, PartialEq, Clone)]
    struct GroupKey(Option<Uuid>, String);
    struct Acc {
        user_id: Uuid,
        trigger: String,
        connection: String,
        level: String,
        e1: i64, e2: i64, e3: i64, e4: i64,
        denied: i64,
        traces: i64,
        last: Option<DateTime<Utc>>,
        reasons: Vec<String>,
        evidence: Vec<RiskEvidence>,
    }
    let mut map: std::collections::HashMap<GroupKey, Acc> = std::collections::HashMap::new();

    for t in &traces {
        let gk = GroupKey(t.api_key_id, t.client.clone());
        let a = map.entry(gk).or_insert_with(|| Acc {
            user_id: t.user_id,
            trigger: t.trigger.clone(),
            connection: t.connection.clone(),
            level: "info".to_owned(),
            e1: 0, e2: 0, e3: 0, e4: 0,
            denied: 0,
            traces: 0, last: None,
            reasons: Vec::new(),
            evidence: Vec::new(),
        });
        a.traces += 1;
        if a.last.is_none_or(|l| t.started_at > l) { a.last = Some(t.started_at); }

        // 同一 key+client 下若出现不同 trigger/connection，取最近一次（按 started_at）。
        if a.last == Some(t.started_at) {
            a.trigger = t.trigger.clone();
            a.connection = t.connection.clone();
        }

        let mut hit = false;
        for r in t.flags.split(',') {
            if r.is_empty() || ignores.is_ignored(r, None) { continue; }
            match r {
                "E1" => a.e1 += 1,
                "E2" => a.e2 += 1,
                "E3" => a.e3 += 1,
                "E4" => a.e4 += 1,
                _ => continue,
            }
            hit = true;
            let reason = reason_of(r);
            if !a.reasons.iter().any(|x| x == reason) {
                a.reasons.push(reason.to_owned());
            }
        }
        if hit {
            let lvl = agent_level(a.e1, a.e2, a.e3, a.e4);
            if rank_of(lvl) > rank_of(&a.level) { a.level = lvl.to_owned(); }
            if a.evidence.len() < 5 {
                a.evidence.push(RiskEvidence {
                    run_id: t.run_id.clone(),
                    flags: t.flags.clone(),
                    risk: t.risk.clone(),
                    started_at: t.started_at,
                    verdict: t.verdict.clone(),
                });
            }
        }
    }

    // 2) 出站被拒次数：按 key 归到对应组；key 未知时按 user 找同 client 的组（尽力而为）。
    let mut eq = ev::Entity::find()
        .filter(ev::Column::Decision.eq("deny"))
        .filter(ev::Column::OccurredAt.gte(since));
    if let Some(uid) = only_user {
        eq = eq.filter(ev::Column::UserId.eq(uid));
    }
    let denied_events = eq.all(db).await?;
    for e in denied_events {
        // 事件没有 client 字段，按 (key_id, user_id) 找到该 key 下的组，把拒绝数摊到
        // 该 key 命中数最高的那一组（悲观归因，避免漏报）。
        let best = map.iter()
            .filter(|(g, a)| g.0 == e.api_key_id && a.user_id == e.user_id)
            .max_by_key(|(_, a)| a.e1 + a.e2 + a.e3 + a.e4)
            .map(|(g, _)| g.clone());
        if let Some(g) = best {
            if let Some(a) = map.get_mut(&g) { a.denied += 1; }
        }
    }

    // 3) Key 元信息 + 属主显示名。
    let key_ids: Vec<Uuid> = map.keys().filter_map(|g| g.0).collect();
    let keys: std::collections::HashMap<Uuid, projecty_entity::api_keys::Model> = if key_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        projecty_entity::api_keys::Entity::find()
            .filter(projecty_entity::api_keys::Column::Id.is_in(key_ids))
            .all(db).await?
            .into_iter().map(|k| (k.id, k)).collect()
    };
    let user_ids: Vec<Uuid> = map.values().map(|a| a.user_id).collect::<std::collections::HashSet<_>>().into_iter().collect();
    let names: std::collections::HashMap<Uuid, String> = if user_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        projecty_entity::users::Entity::find()
            .filter(projecty_entity::users::Column::Id.is_in(user_ids))
            .all(db).await?
            .into_iter()
            .map(|u| (u.id, if u.display_name.is_empty() { u.account } else { u.display_name }))
            .collect()
    };

    let mut rows: Vec<KeyRiskRow> = map.into_iter().map(|(gk, a)| {
        let (key_name, key_prefix, key_revoked) = gk.0.as_ref().and_then(|id| keys.get(id))
            .map(|k| (k.name.clone(), k.key_prefix.clone(), k.revoked_at.is_some()))
            .unwrap_or_else(|| ("历史数据（无 Key 信息）".to_owned(), "—".to_owned(), true));
        KeyRiskRow {
            key_id: gk.0,
            key_name,
            key_prefix,
            key_revoked,
            user_id: a.user_id,
            owner_name: names.get(&a.user_id).cloned().unwrap_or_else(|| a.user_id.to_string()),
            client: gk.1,
            trigger: a.trigger,
            connection: a.connection,
            level: a.level,
            e1: a.e1, e2: a.e2, e3: a.e3, e4: a.e4,
            denied: a.denied,
            trace_count: a.traces,
            last_seen: a.last,
            reasons: a.reasons,
            evidence: a.evidence,
        }
    }).collect();
    rows.sort_by(|a, b| {
        rank_of(&b.level).cmp(&rank_of(&a.level))
            .then((b.e1 + b.e2 + b.e3 + b.e4).cmp(&(a.e1 + a.e2 + a.e3 + a.e4)))
            .then(b.denied.cmp(&a.denied))
    });
    Ok(rows)
}

fn rank_of(level: &str) -> u8 {
    match level { "critical" => 4, "high" => 3, "warn" => 2, _ => 1 }
}

#[cfg(test)]
mod ignore_tests {
    use super::*;
    use crate::modules::audit::rule_ignores::IgnoreSet;

    fn trace_row(flags: &str, risk: &str) -> projecty_entity::agent_run_traces::Model {
        projecty_entity::agent_run_traces::Model {
            id: Uuid::now_v7(), user_id: Uuid::nil(), api_key_id: None, run_id: "r".into(),
            actor: "a".into(), connection: "c".into(), trigger: "manual".into(),
            client: "builtin".into(), verdict: "completed".into(),
            risk: risk.into(), flags: flags.into(), step_count: 1, trace: None,
            started_at: Utc::now(), ended_at: None, created_at: Utc::now(),
        }
    }

    #[test]
    fn agent_level_maps_by_highest_rule() {
        assert_eq!(agent_level(1, 0, 0, 0), "critical", "有 E1 就是临界");
        assert_eq!(agent_level(0, 1, 0, 0), "high");
        assert_eq!(agent_level(0, 0, 1, 0), "high");
        assert_eq!(agent_level(0, 0, 0, 1), "warn");
        assert_eq!(agent_level(0, 0, 0, 0), "info");
    }

    #[test]
    fn ignored_e_rule_is_dropped_and_risk_recomputed() {
        let mut row = trace_row("E1,E4", "critical");
        let mut ignores = IgnoreSet::default();
        ignores.insert_global_for_test("E1");
        apply_ignores(&mut row, &ignores);
        assert_eq!(row.flags, "E4");
        assert_eq!(row.risk, "warn", "E1 被忽略后按剩余 E4 重算");
    }

    #[test]
    fn egress_event_input_tolerates_missing_run_id_and_actor() {
        // 代理层事件没有 run_id/actor（客户端上报时省略这两个键）。必填反序列化会让
        // 整批 422 拒收 ⇒ 游标卡死 ⇒ 网页端一条记录都看不到（2026-12-20 修）。
        let raw = r#"{"at":"2026-12-20T10:00:00+08:00","source":"connect","target":"evil:443","method":"CONNECT","decision":"deny","direction":"egress","risk":"warn","rule":"deny:default"}"#;
        let ev: EgressEventInput = serde_json::from_str(raw).unwrap();
        assert_eq!(ev.run_id, "");
        assert_eq!(ev.actor, "");
        assert_eq!(ev.target, "evil:443");

        // 整批里一条缺字段、一条带字段，都必须反序列化成功。
        let with_run = raw.replace("\"source\"", "\"run_id\":\"r1\",\"actor\":\"总裁\",\"source\"");
        let batch: Vec<EgressEventInput> = serde_json::from_str(&format!("[{raw},{with_run}]")).unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].run_id, "");
        assert_eq!(batch[1].run_id, "r1");
    }
}
