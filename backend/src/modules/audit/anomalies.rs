//! 时序异常检测（docs/14 §3；一期 A1/A2/A4/A5，二期 A3/A7/A9/A11/A12，三期-a A8，
//! 四期 A13/A14/A15——docs/18 §4 Agent 治理增强）。
//!
//! 统一原则（§5.3）：SQL 只做分组粗筛（时间桶 + COUNT），精确判断拉回 Rust 内存算。
//! - A2/A4/A5/A11/A13/A14：epoch 时间桶 GROUP BY 直出
//! - A1 状态震荡 / A3 重复创建 / A7 人机冲突 / A9 顺序颠倒 / A12 删后重建：
//!   反向、相似度、互斥等判断 SQL 难表达，取窗口内序列回内存算（候选行百级）
//! - A8 规则拒绝风暴：按 (api_key, 动作, 桶) 粗筛后内存合并成桶级事件
//! - A15 Kill Switch 绕过：读 system_settings 单行状态后单查询直出
//!
//! 口径（docs/16 §2.4）：除 A8 只看 result='blocked' 外，其余规则只统计
//! result='success' 的日志——被规则拒绝的操作不污染既有规则（如连续 block 不报 A5）。
//!
//! 阈值全部集中在本文件顶部常量（§6 声明可调，上线后按误报率调）。

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use projecty_entity::{api_keys, operation_logs, project_statuses, system_settings, tasks, wikis};
use sea_orm::{ColumnTrait, DatabaseBackend, DatabaseConnection, EntityTrait, ExprTrait, FromQueryResult, QueryFilter, QueryOrder, Select, Statement, Value};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::risk::RiskLevel;

// ---- 阈值常量（docs/14 §3 定义，集中管理可整体调优） ----

/// A1 状态震荡：同 task 30 分钟内 ≥3 次流转且存在反向（A→B→A）
const A1_WINDOW: Duration = Duration::minutes(30);
const A1_MIN_TRANSITIONS: usize = 3;
/// A2 同字段反复：同 task 同一字段 10 分钟桶内 ≥3 次 update
const A2_BUCKET_SECS: u32 = 600;
const A2_MIN_COUNT: i64 = 3;
/// A4 批量滥用：单 api_key 1 分钟桶内修改 ≥10 个不同 task
const A4_BUCKET_SECS: u32 = 60;
const A4_MIN_DISTINCT_TASKS: i64 = 10;
/// A5 高频调用：单 api_key 1 分钟桶内 ≥20 条日志（日志条数，非真实请求数——GET 不落日志）
const A5_BUCKET_SECS: u32 = 60;
const A5_MIN_COUNT: i64 = 20;
/// A8 规则拒绝风暴：单 api_key 10 分钟桶内被流转规则拒绝 ≥3 次（只看 mcp/openapi，web 用户手滑不报）
const A8_BUCKET_SECS: u32 = 600;
const A8_MIN_COUNT: i64 = 3;
/// A3 重复创建：同 project 10 分钟窗口内 ≥2 个标题高度相似的任务
const A3_WINDOW: Duration = Duration::minutes(10);
/// A3 标题相似判定：归一化后相等 / 互为前缀 / 公共前缀 ≥8 字符且 ≥ 较短标题的 60%
const A3_MIN_COMMON_PREFIX: usize = 8;
/// A7 人机冲突：同 task 5 分钟窗口内 web 与非 web 交替修改且后者把前者改回
const A7_WINDOW: Duration = Duration::minutes(5);
/// A9 顺序颠倒：transition 到 done 后 10 分钟内又补录工时/改字段；
/// 宽限 30s 排除完成时自动落账工时（auto_log_completion_work 与流转同事务写入）
const A9_WINDOW: Duration = Duration::minutes(10);
const A9_GRACE: Duration = Duration::seconds(30);
/// A11 文档编辑震荡：同 wiki 10 分钟桶内非 web 来源 ≥5 次 save（只看主日志，fan-out 行不重复计）
const A11_BUCKET_SECS: u32 = 600;
const A11_MIN_COUNT: i64 = 5;
/// A12 删后重建：同 project 10 分钟内同标题 wiki 先 delete 后 create
const A12_WINDOW: Duration = Duration::minutes(10);
/// A13 拒绝突发：单 api_key 1 分钟桶内 blocked ≥5 次（急性爆发信号）。
/// 与 A8 互补：A8 是 10 分钟 ≥3 次的慢性拒绝风暴，A13 抓 1 分钟级瞬间爆发；
/// 同一事件可能同时命中两条规则，属预期（同一失控信号的两个时间粒度视角）。
const A13_BUCKET_SECS: u32 = 60;
const A13_MIN_COUNT: i64 = 5;
/// A14 状态 churn：Agent 对同一任务 10 分钟桶内流转 ≥10 次（只看流转量，不要求回跳）。
/// 与 A1 互补：A1 看 30 分钟内 ≥3 次且存在 A→B→A 回跳（任何来源），
/// A14 只看 agent（mcp/openapi）的高频流转，编排混乱也会触发。
const A14_BUCKET_SECS: u32 = 600;
const A14_MIN_COUNT: i64 = 10;
/// A15 Kill Switch 绕过：激活后仍有 success 写日志（正常应为 0——中间件会把写请求挡成 503）。
/// 宽限 10s 排除激活瞬间已在飞行中的请求收尾落库，避免每次激活都误报。
const A15_GRACE: Duration = Duration::seconds(10);

/// 各类信号的返回上限（防御性：窗口最长 7 天，异常爆发时防止响应过大）
const MAX_EVENTS_PER_RULE: u64 = 100;

#[derive(Debug, Deserialize)]
pub struct AnomalyQuery {
    pub project_id: Option<Uuid>,
    /// 回看窗口：`30m` / `24h`（默认） / `7d`，钳制在 [15min, 7d]
    pub window: Option<String>,
}

impl AnomalyQuery {
    pub fn parsed_window(&self) -> Duration {
        let raw = self.window.as_deref().unwrap_or("24h");
        let (num, unit) = raw.split_at(raw.len().saturating_sub(1));
        let n: i64 = num.parse().unwrap_or(24);
        let d = match unit {
            "m" => Duration::minutes(n),
            "h" => Duration::hours(n),
            "d" => Duration::days(n),
            _ => Duration::hours(24),
        };
        d.clamp(Duration::minutes(15), Duration::days(7))
    }
}

/// 聚合后的异常事件（不是逐条日志，见 docs/14 §5.3）。
#[derive(Debug, Serialize)]
pub struct AnomalyEvent {
    /// 规则编号：A1/A2/A3/A4/A5/A7/A8/A9/A11/A12/A13/A14/A15
    pub rule: &'static str,
    pub level: RiskLevel,
    pub summary: String,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub task_key: Option<String>,
    pub api_key_id: Option<Uuid>,
    pub key_prefix: Option<String>,
    /// wiki 类事件（A11/A12）的文档 id；task 类事件为 None
    pub target_id: Option<Uuid>,
    /// wiki 类事件的文档标题（enrich 阶段补）
    pub wiki_title: Option<String>,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    pub event_count: i64,
    /// 命中的日志 id 样本（最多 20 条，前端可跳转日志集合）
    pub sample_log_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct AnomalyListResponse {
    pub items: Vec<AnomalyEvent>,
    pub since: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

/// 权限范围（与 admin_logs 一致）：None = super_admin 全量；
/// Some(ids) = 自己的操作 OR 自己管理的项目内操作。
pub struct AnomalyScope {
    pub actor_user_id: Uuid,
    pub managed_project_ids: Option<Vec<Uuid>>,
    pub project_id: Option<Uuid>,
}

pub async fn detect(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let mut events = Vec::new();
    events.extend(detect_a2(db, scope, since).await?);
    events.extend(detect_a4(db, scope, since).await?);
    events.extend(detect_a5(db, scope, since).await?);
    events.extend(detect_a8(db, scope, since).await?);
    events.extend(detect_a11(db, scope, since).await?);
    events.extend(detect_a1(db, scope, since).await?);
    events.extend(detect_a3(db, scope, since).await?);
    events.extend(detect_a7(db, scope, since).await?);
    events.extend(detect_a9(db, scope, since).await?);
    events.extend(detect_a12(db, scope, since).await?);
    events.extend(detect_a13(db, scope, since).await?);
    events.extend(detect_a14(db, scope, since).await?);
    events.extend(detect_a15(db, scope, since).await?);

    // 补充展示字段：task_key / key_prefix / wiki_title
    enrich(db, &mut events).await?;

    // 过滤被忽略的规则（「忽略该规则」功能）：A 系列列表与扫描器都经这里，一处过滤全链路生效。
    let ignores = super::rule_ignores::load_ignores(db).await?;
    super::rule_ignores::filter_events(&mut events, &ignores);

    events.sort_by_key(|e| std::cmp::Reverse(e.window_end));
    Ok(events)
}

// 异常事件摘要里出现的 action 是 operation_logs 的机器枚举（status_transition 之类），
// 直接拼给用户是黑话。这里做展示短名翻译；不认识的保留原文（方便排查时反查规则）。
fn action_short(action: &str) -> &str {
    match action {
        "status_transition" => "流转状态",
        "transition" => "流转",
        "move" => "移动任务",
        "create" => "创建",
        "update" => "更新",
        "assign" => "分配",
        "label_added" => "加标签",
        "label_removed" => "删标签",
        "dependency_added" => "加依赖",
        "dependency_removed" => "删依赖",
        "comment_created" => "评论",
        "comment_deleted" => "删评论",
        "work_log_created" => "登记工时",
        "work_log_updated" => "改工时",
        "work_log_deleted" => "删工时",
        "defer" => "顺延",
        "copy" => "复制",
        "override_assignee" => "越界改派",
        "override_status" => "越界改状态",
        "values_upserted" => "填字段值",
        "upload" => "上传附件",
        "task_imported_created" => "导入创建",
        "task_imported_update" => "导入更新",
        other => other,
    }
}

// ---------- A2 同字段反复修改 ----------

#[derive(Debug, FromQueryResult)]
struct A2Row {
    task_id: Uuid,
    field: String,
    project_id: Option<Uuid>,
    bucket_start: DateTime<Utc>,
    cnt: i64,
    last_at: DateTime<Utc>,
    sample_ids: Option<String>,
}

async fn detect_a2(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let (clause, mut values) = scope_clause(scope);
    // A2 查的是「**同一个字段**被反复改」（重试循环 / 目标不明确），不是「同一任务写了几次」。
    // 所以按 `diff` 里的字段 key 拆行计数：一次 update 改 5 个字段各记 1 次，
    // 10 分钟内把标题、截止日、负责人各改一遍不算；同一个标题改 3 遍才算。
    //
    // 只认 `update`（真正的字段写入）：
    //   · status_transition / move：状态变化由 A1（震荡）/ A14（agent churn）负责，别重复报；
    //   · update_pending_approval / pending_change_approved / override_*：审批与越界留痕的
    //     **派生行**，本身没改任务字段——2026-10-31 用户批量清理审批单时被 A2 误报就是这类；
    //   · upload / values_upserted：每个附件 / 字段值一条日志，批量操作天然多次；
    //   · create / delete / label_* / dependency_* 等：不是字段修改。
    // 白名单而非黑名单：以后新增的动作默认不进来，避免又一个「派生行」混进计数。
    let sql = format!(
        r#"SELECT ol.task_id, ol.project_id, f.field AS field,
                  to_timestamp(floor(extract(epoch from ol.created_at) / {A2_BUCKET_SECS}) * {A2_BUCKET_SECS}) AS bucket_start,
                  COUNT(*) AS cnt,
                  MAX(ol.created_at) AS last_at,
                  array_to_string((array_agg(ol.id ORDER BY ol.created_at))[1:20], ',') AS sample_ids
           FROM operation_logs ol
           CROSS JOIN LATERAL jsonb_object_keys(ol.diff) AS f(field)
           WHERE ol.created_at >= $1 AND ol.module = 'task' AND ol.action = 'update'
                 AND ol.task_id IS NOT NULL AND ol.result = 'success' AND jsonb_typeof(ol.diff) = 'object'{clause}
           GROUP BY ol.task_id, ol.project_id, f.field, bucket_start
           HAVING COUNT(*) >= {A2_MIN_COUNT}
           ORDER BY last_at DESC
           LIMIT {MAX_EVENTS_PER_RULE}"#
    );
    let mut all_values = vec![Value::from(since)];
    all_values.append(&mut values);
    let rows = A2Row::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, all_values)).all(db).await?;

    // 同一任务同一桶里多个字段都命中时合成一条事件：告警去重键是 `A2:{task_id}:{window_end 至秒}`，
    // 一条循环往往在同一秒里把多个字段一起改，拆成多条会被去重吞掉。明细放进 summary。
    #[derive(Default)]
    struct Acc {
        fields: Vec<(String, i64)>,
        count: i64,
        last_at: Option<DateTime<Utc>>,
        samples: Vec<Uuid>,
    }
    let mut by_key: HashMap<(Uuid, Option<Uuid>, DateTime<Utc>), Acc> = HashMap::new();
    for r in rows {
        let acc = by_key.entry((r.task_id, r.project_id, r.bucket_start)).or_default();
        acc.fields.push((r.field, r.cnt));
        acc.count += r.cnt;
        acc.last_at = Some(acc.last_at.map_or(r.last_at, |t| std::cmp::Ord::max(t, r.last_at)));
        acc.samples.extend(parse_sample_ids(r.sample_ids));
    }

    let mut events: Vec<AnomalyEvent> = by_key
        .into_iter()
        .map(|((task_id, project_id, bucket_start), mut acc)| {
            acc.fields.sort_by(|a, b| b.1.cmp(&a.1));
            let breakdown = acc
                .fields
                .iter()
                .map(|(field, cnt)| format!("「{}」{} 次", super::service::field_label(field), cnt))
                .collect::<Vec<_>>()
                .join("、");
            AnomalyEvent {
                rule: "A2",
                level: RiskLevel::High,
                summary: format!("10 分钟内反复修改同一任务的 {breakdown}（疑似重试循环）"),
                project_id,
                task_id: Some(task_id),
                task_key: None,
                api_key_id: None,
                key_prefix: None,
                target_id: None,
                wiki_title: None,
                window_start: bucket_start,
                window_end: acc.last_at.unwrap_or(bucket_start),
                event_count: acc.count,
                sample_log_ids: acc.samples.into_iter().take(20).collect(),
            }
        })
        .collect();
    events.sort_by_key(|e| std::cmp::Reverse(e.window_end));
    events.truncate(MAX_EVENTS_PER_RULE as usize);
    Ok(events)
}

// ---------- A4 批量滥用 / A5 高频调用（同一查询形状） ----------

#[derive(Debug, FromQueryResult)]
struct KeyBucketRow {
    api_key_id: Uuid,
    bucket_start: DateTime<Utc>,
    cnt: i64,
    last_at: DateTime<Utc>,
    sample_ids: Option<String>,
}

async fn detect_a4(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let (clause, mut values) = scope_clause(scope);
    let sql = format!(
        r#"SELECT api_key_id,
                  to_timestamp(floor(extract(epoch from created_at) / {A4_BUCKET_SECS}) * {A4_BUCKET_SECS}) AS bucket_start,
                  COUNT(DISTINCT task_id) AS cnt,
                  MAX(created_at) AS last_at,
                  array_to_string((array_agg(id ORDER BY created_at))[1:20], ',') AS sample_ids
           FROM operation_logs
           WHERE created_at >= $1 AND api_key_id IS NOT NULL AND module = 'task' AND task_id IS NOT NULL
                 AND result = 'success'{clause}
           GROUP BY api_key_id, bucket_start
           HAVING COUNT(DISTINCT task_id) >= {A4_MIN_DISTINCT_TASKS}
           ORDER BY last_at DESC
           LIMIT {MAX_EVENTS_PER_RULE}"#
    );
    let mut all_values = vec![Value::from(since)];
    all_values.append(&mut values);
    let rows = KeyBucketRow::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, all_values))
        .all(db)
        .await?;

    Ok(rows
        .into_iter()
        .map(|r| key_bucket_event("A4", RiskLevel::High, format!("1 分钟内修改了 {} 个不同任务（疑似批量滥用/脚本失控）", r.cnt), r))
        .collect())
}

async fn detect_a5(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let (clause, mut values) = scope_clause(scope);
    let sql = format!(
        r#"SELECT api_key_id,
                  to_timestamp(floor(extract(epoch from created_at) / {A5_BUCKET_SECS}) * {A5_BUCKET_SECS}) AS bucket_start,
                  COUNT(*) AS cnt,
                  MAX(created_at) AS last_at,
                  array_to_string((array_agg(id ORDER BY created_at))[1:20], ',') AS sample_ids
           FROM operation_logs
           WHERE created_at >= $1 AND api_key_id IS NOT NULL AND result = 'success'{clause}
           GROUP BY api_key_id, bucket_start
           HAVING COUNT(*) >= {A5_MIN_COUNT}
           ORDER BY last_at DESC
           LIMIT {MAX_EVENTS_PER_RULE}"#
    );
    let mut all_values = vec![Value::from(since)];
    all_values.append(&mut values);
    let rows = KeyBucketRow::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, all_values))
        .all(db)
        .await?;

    Ok(rows
        .into_iter()
        .map(|r| key_bucket_event("A5", RiskLevel::Medium, format!("1 分钟内产生 {} 条操作日志（高频调用，轮询/重试风暴前兆）", r.cnt), r))
        .collect())
}

fn key_bucket_event(rule: &'static str, level: RiskLevel, summary: String, r: KeyBucketRow) -> AnomalyEvent {
    AnomalyEvent {
        rule,
        level,
        summary,
        project_id: None,
        task_id: None,
        task_key: None,
        api_key_id: Some(r.api_key_id),
        key_prefix: None,
        target_id: None,
        wiki_title: None,
        window_start: r.bucket_start,
        window_end: r.last_at,
        event_count: r.cnt,
        sample_log_ids: parse_sample_ids(r.sample_ids),
    }
}

// ---------- A8 规则拒绝风暴（SQL 按动作粗筛 + 内存按 (api_key, bucket) 合并） ----------

#[derive(Debug, FromQueryResult)]
struct A8Row {
    api_key_id: Uuid,
    action: String,
    bucket_start: DateTime<Utc>,
    cnt: i64,
    last_at: DateTime<Utc>,
    sample_ids: Option<String>,
}

async fn detect_a8(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    // 只看 agent 来源的被拒日志（web 用户手滑被 block 不报）
    let (clause, mut values) = scope_clause(scope);
    let sql = format!(
        r#"SELECT api_key_id, action,
                  to_timestamp(floor(extract(epoch from created_at) / {A8_BUCKET_SECS}) * {A8_BUCKET_SECS}) AS bucket_start,
                  COUNT(*) AS cnt,
                  MAX(created_at) AS last_at,
                  array_to_string((array_agg(id ORDER BY created_at))[1:20], ',') AS sample_ids
           FROM operation_logs
           WHERE created_at >= $1 AND result = 'blocked'
                 AND request_source IN ('mcp', 'openapi') AND api_key_id IS NOT NULL{clause}
           GROUP BY api_key_id, action, bucket_start
           ORDER BY last_at DESC"#
    );
    let mut all_values = vec![Value::from(since)];
    all_values.append(&mut values);
    let rows = A8Row::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, all_values)).all(db).await?;

    // 粗筛行是 (api_key, action, bucket) 粒度, 内存按 (api_key, bucket) 合并出动作明细
    let mut groups: HashMap<(Uuid, DateTime<Utc>), Vec<A8Row>> = HashMap::new();
    for row in rows {
        groups.entry((row.api_key_id, row.bucket_start)).or_default().push(row);
    }

    let mut events = Vec::new();
    for ((api_key_id, bucket_start), mut group) in groups {
        let total: i64 = group.iter().map(|r| r.cnt).sum();
        if total < A8_MIN_COUNT {
            continue;
        }
        group.sort_by_key(|b| std::cmp::Reverse(b.cnt));
        let breakdown = group.iter().map(|r| format!("{}×{}", action_short(&r.action), r.cnt)).collect::<Vec<_>>().join(", ");
        let window_end = group.iter().map(|r| r.last_at).max().unwrap_or(bucket_start);
        let sample_log_ids = group.iter().flat_map(|r| parse_sample_ids(r.sample_ids.clone())).take(20).collect();
        events.push(AnomalyEvent {
            rule: "A8",
            // docs/16 §3 原定 medium；三期-b 评审裁决升为 high——拒绝风暴是 agent
            // 失控死循环信号，需满足验收 1「A8 触发站内通知 + webhook」。
            level: RiskLevel::High,
            summary: format!("10 分钟内被流转规则拒绝 {} 次（{}，疑似拒绝风暴/死循环重试）", total, breakdown),
            project_id: None,
            task_id: None,
            task_key: None,
            api_key_id: Some(api_key_id),
            key_prefix: None,
            target_id: None,
            wiki_title: None,
            window_start: bucket_start,
            window_end,
            event_count: total,
            sample_log_ids,
        });
    }

    Ok(cap_events(events))
}

// ---------- A1 状态震荡（取回内存滑窗） ----------

async fn detect_a1(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let rows = scoped_select(scope)
        .filter(operation_logs::Column::Module.eq("task"))
        .filter(operation_logs::Column::Action.is_in(["status_transition", "move"]))
        .filter(operation_logs::Column::CreatedAt.gte(since))
        .order_by_asc(operation_logs::Column::CreatedAt)
        .all(db)
        .await?;

    // 按 task 分组（时间已全局升序，组内天然有序）
    let mut by_task: HashMap<Uuid, Vec<&operation_logs::Model>> = HashMap::new();
    for row in &rows {
        if let Some(tid) = row.task_id {
            by_task.entry(tid).or_default().push(row);
        }
    }

    let mut events = Vec::new();
    for (task_id, points) in by_task {
        if let Some(hit) = sliding_reversal(&points) {
            let project_id = points.first().and_then(|p| p.project_id);
            events.push(AnomalyEvent {
                rule: "A1",
                level: RiskLevel::High,
                summary: format!("30 分钟内状态流转 {} 次且出现回跳（A→B→A，疑似状态震荡）", hit.count),
                project_id,
                task_id: Some(task_id),
                task_key: None,
                api_key_id: None,
                key_prefix: None,
                target_id: None,
                wiki_title: None,
                window_start: hit.start_at,
                window_end: hit.end_at,
                event_count: hit.count as i64,
                sample_log_ids: hit.sample,
            });
        }
    }
    Ok(events)
}

/// A1 命中结果：取命中窗口中流转次数最多的一个。
struct A1Hit {
    count: usize,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    sample: Vec<Uuid>,
}

/// 单个任务的流转序列（按时间升序）上滑窗：
/// 任意 30 分钟窗口内 ≥3 次流转且存在「回跳到先前离开的状态」即命中。
/// 一个任务最多报一个事件（取命中窗口中流转次数最多的）。
fn sliding_reversal(points: &[&operation_logs::Model]) -> Option<A1Hit> {
    // 预解 from/to 状态；缺 diff 的行不参与（保持下标对齐）
    let transitions: Vec<Option<(Uuid, Uuid)>> = points
        .iter()
        .map(|p| {
            let from = json_uuid(&p.diff, "from_status_id")?;
            let to = json_uuid(&p.diff, "to_status_id")?;
            Some((from, to))
        })
        .collect();

    let mut best: Option<(usize, usize, usize)> = None; // (count, i, j)
    let mut i = 0;
    for j in 0..points.len() {
        while points[j].created_at - points[i].created_at > A1_WINDOW {
            i += 1;
        }
        let count = j - i + 1;
        if count < A1_MIN_TRANSITIONS {
            continue;
        }
        // 窗口内存在 a < b 使 to_b == from_a：回到了早先离开的状态（A→B→…→A）
        let mut reversal = false;
        'outer: for a in i..=j {
            let Some((from_a, _)) = transitions[a] else { continue };
            for &(_, to_b) in transitions[(a + 1)..=j].iter().flatten() {
                if to_b == from_a {
                    reversal = true;
                    break 'outer;
                }
            }
        }
        if reversal && best.is_none_or(|(c, _, _)| count > c) {
            best = Some((count, i, j));
        }
    }

    let (count, bi, bj) = best?;
    let sample = points[bi..=bj].iter().take(20).map(|p| p.id).collect();
    Some(A1Hit {
        count,
        start_at: points[bi].created_at,
        end_at: points[bj].created_at,
        sample,
    })
}

// ---------- 共用（内存检测器） ----------

/// 带 scope 过滤的 operation_logs 查询（A1/A3/A7/A9/A12 共用）
/// 三期-a：只统计 result='success'，被规则拒绝的操作不污染既有规则
fn scoped_select(scope: &AnomalyScope) -> Select<operation_logs::Entity> {
    let mut q = operation_logs::Entity::find().filter(operation_logs::Column::Result.eq("success"));
    if let Some(managed) = &scope.managed_project_ids {
        q = q.filter(operation_logs::Column::ActorUserId.eq(scope.actor_user_id).or(operation_logs::Column::ProjectId.is_in(managed.clone())));
    }
    if let Some(pid) = scope.project_id {
        q = q.filter(operation_logs::Column::ProjectId.eq(pid));
    }
    q
}

/// 按时间倒序截断到单规则上限
fn cap_events(mut events: Vec<AnomalyEvent>) -> Vec<AnomalyEvent> {
    events.sort_by_key(|b| std::cmp::Reverse(b.window_end));
    events.truncate(MAX_EVENTS_PER_RULE as usize);
    events
}

fn normalize_title(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 标题相似：归一化相等 / 互为前缀 / 公共前缀 >= A3_MIN_COMMON_PREFIX 且 >= 较短标题 60%
fn titles_similar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.starts_with(b) || b.starts_with(a) {
        return true;
    }
    let common = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let shorter = a.chars().count().min(b.chars().count());
    common >= A3_MIN_COMMON_PREFIX && common * 5 >= shorter * 3
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut t: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        t.push('…');
    }
    t
}

/// 从 wiki 日志提取文档标题：create 优先 output_snapshot.title，兜底从 summary《…》解析（delete 只能走解析）
fn wiki_op_title(log: &operation_logs::Model) -> Option<String> {
    if log.action == "create"
        && let Some(t) = log.output_snapshot.as_ref().and_then(|v| v.get("title")).and_then(|v| v.as_str())
        && !t.trim().is_empty()
    {
        return Some(t.trim().to_string());
    }
    let summary = log.summary.as_str();
    let start = summary.find('《')? + '《'.len_utf8();
    let end = summary[start..].find('》')? + start;
    let title = summary[start..end].trim();
    (!title.is_empty()).then(|| title.to_string())
}

// ---------- A3：重复创建 ----------

async fn detect_a3(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let rows = scoped_select(scope)
        .filter(operation_logs::Column::Module.eq("task"))
        .filter(operation_logs::Column::Action.eq("create"))
        .filter(operation_logs::Column::CreatedAt.gte(since))
        .order_by_asc(operation_logs::Column::CreatedAt)
        .all(db)
        .await?;

    // 按 project 分组（时间已全局升序，组内天然有序）；标题取自 snapshot.title
    let mut by_project: HashMap<Uuid, Vec<&operation_logs::Model>> = HashMap::new();
    for log in &rows {
        let Some(pid) = log.project_id else { continue };
        let norm = norm_title_of(log);
        if norm.chars().count() < 2 {
            continue;
        }
        by_project.entry(pid).or_default().push(log);
    }

    let mut events = Vec::new();
    for (pid, logs) in &by_project {
        let norms: Vec<String> = logs.iter().map(|l| norm_title_of(l)).collect();
        let mut consumed = vec![false; logs.len()];
        for i in 0..logs.len() {
            if consumed[i] {
                continue;
            }
            // 贪心聚类：以 i 为锚，吸收窗口内所有标题相似的后续创建
            let mut cluster = vec![i];
            for j in (i + 1)..logs.len() {
                if consumed[j] {
                    continue;
                }
                if logs[j].created_at - logs[i].created_at > A3_WINDOW {
                    break;
                }
                if titles_similar(&norms[i], &norms[j]) {
                    consumed[j] = true;
                    cluster.push(j);
                }
            }
            if cluster.len() >= 2 {
                consumed[i] = true;
                let first = logs[cluster[0]];
                let last = logs[cluster[cluster.len() - 1]];
                let sample_title = truncate_chars(raw_title_of(first).unwrap_or(""), 20);
                events.push(AnomalyEvent {
                    rule: "A3",
                    level: RiskLevel::Medium,
                    summary: format!("10 分钟内创建 {} 个标题高度相似的任务（「{}」，疑似重试产生脏数据）", cluster.len(), sample_title),
                    project_id: Some(*pid),
                    task_id: None,
                    task_key: None,
                    api_key_id: None,
                    key_prefix: None,
                    target_id: None,
                    wiki_title: None,
                    window_start: first.created_at,
                    window_end: last.created_at,
                    event_count: cluster.len() as i64,
                    sample_log_ids: cluster.iter().take(20).map(|&k| logs[k].id).collect(),
                });
            }
        }
    }
    Ok(cap_events(events))
}

fn raw_title_of(log: &operation_logs::Model) -> Option<&str> {
    log.snapshot.as_ref()?.get("title")?.as_str()
}

fn norm_title_of(log: &operation_logs::Model) -> String {
    raw_title_of(log).map(normalize_title).unwrap_or_default()
}

// ---------- A7：人机冲突 ----------

async fn detect_a7(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let rows = scoped_select(scope)
        .filter(operation_logs::Column::Module.eq("task"))
        .filter(operation_logs::Column::Action.is_in(["status_transition", "move", "update"]))
        .filter(operation_logs::Column::TaskId.is_not_null())
        .filter(operation_logs::Column::RequestSource.is_in(["web", "mcp", "openapi"]))
        .filter(operation_logs::Column::CreatedAt.gte(since))
        .order_by_asc(operation_logs::Column::CreatedAt)
        .all(db)
        .await?;

    let mut by_task: HashMap<Uuid, Vec<&operation_logs::Model>> = HashMap::new();
    for log in &rows {
        if let Some(tid) = log.task_id {
            by_task.entry(tid).or_default().push(log);
        }
    }

    let mut events = Vec::new();
    for (tid, logs) in &by_task {
        // 滑窗：窗口内存在「web 与非 web 之间的改回对」即命中；每 task 取冲突字段最多的窗口
        let mut best: Option<(usize, usize, Vec<String>)> = None; // (i, j, fields)
        for i in 0..logs.len() {
            let mut fields: HashSet<String> = HashSet::new();
            for j in i..logs.len() {
                if logs[j].created_at - logs[i].created_at > A7_WINDOW {
                    break;
                }
                // 与窗口内之前的日志两两判定：必须一个是 web、一个是非 web（人机对）
                for k in i..j {
                    let k_web = logs[k].request_source == "web";
                    let j_web = logs[j].request_source == "web";
                    if k_web == j_web {
                        continue;
                    }
                    for f in reverted_fields(logs[k], logs[j]) {
                        fields.insert(f);
                    }
                }
                if !fields.is_empty() {
                    let better = match &best {
                        None => true,
                        Some((_, _, bf)) => fields.len() > bf.len(),
                    };
                    if better {
                        let mut fv: Vec<String> = fields.iter().cloned().collect();
                        fv.sort();
                        best = Some((i, j, fv));
                    }
                }
            }
        }
        if let Some((i, j, fv)) = best {
            let field_str = fv.join("、");
            events.push(AnomalyEvent {
                rule: "A7",
                level: RiskLevel::High,
                summary: format!("5 分钟内人与 agent 交替修改且互相覆盖（字段：{field_str}，{} 处冲突）", fv.len()),
                project_id: logs[i].project_id,
                task_id: Some(*tid),
                task_key: None,
                api_key_id: None,
                key_prefix: None,
                target_id: None,
                wiki_title: None,
                window_start: logs[i].created_at,
                window_end: logs[j].created_at,
                event_count: (j - i + 1) as i64,
                sample_log_ids: logs[i..=j].iter().take(20).map(|l| l.id).collect(),
            });
        }
    }
    Ok(cap_events(events))
}

/// 判定 b 是否把 a 的修改改了回去；返回被改回的字段名列表
fn reverted_fields(a: &operation_logs::Model, b: &operation_logs::Model) -> Vec<String> {
    let mut out = Vec::new();
    let a_trans = a.action == "status_transition" || a.action == "move";
    let b_trans = b.action == "status_transition" || b.action == "move";
    if a_trans && b_trans {
        // 严格反向：a: X→Y，b: Y→X
        if let (Some((af, at)), Some((bf, bt))) = (transition_pair(a), transition_pair(b))
            && af == bt
            && at == bf
            && af != at
        {
            out.push("status".to_string());
        }
        return out;
    }
    if a.action == "update" && b.action == "update" {
        let (Some(ad), Some(bd)) = (a.diff.as_ref(), b.diff.as_ref()) else {
            return out;
        };
        let (Some(ad), Some(bd)) = (ad.as_object(), bd.as_object()) else {
            return out;
        };
        let old = a.snapshot.as_ref().and_then(|v| v.as_object());
        for (key, b_new) in bd {
            // a 改过这个字段（a 的新值 != 旧值），且 b 的新值 == a 之前的旧值
            let Some(a_new) = ad.get(key) else { continue };
            let old_val = old.and_then(|o| o.get(key));
            if Some(a_new) != old_val && old_val == Some(b_new) {
                out.push(key.clone());
            }
        }
    }
    out
}

fn transition_pair(log: &operation_logs::Model) -> Option<(Uuid, Uuid)> {
    let from = json_uuid(&log.diff, "from_status_id")?;
    let to = json_uuid(&log.diff, "to_status_id")?;
    Some((from, to))
}

// ---------- A9：顺序颠倒 ----------

async fn detect_a9(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    // done 类状态 id 集
    let mut done_q = project_statuses::Entity::find().filter(project_statuses::Column::Category.eq("done"));
    if let Some(pid) = scope.project_id {
        done_q = done_q.filter(project_statuses::Column::ProjectId.eq(pid));
    }
    let done_ids: HashSet<Uuid> = done_q.all(db).await?.into_iter().map(|s| s.id).collect();
    if done_ids.is_empty() {
        return Ok(vec![]);
    }

    let rows = scoped_select(scope)
        .filter(operation_logs::Column::Module.is_in(["task", "work_log"]))
        .filter(operation_logs::Column::TaskId.is_not_null())
        .filter(operation_logs::Column::CreatedAt.gte(since))
        .order_by_asc(operation_logs::Column::CreatedAt)
        .all(db)
        .await?;

    let mut by_task: HashMap<Uuid, Vec<&operation_logs::Model>> = HashMap::new();
    for log in &rows {
        if let Some(tid) = log.task_id {
            by_task.entry(tid).or_default().push(log);
        }
    }

    let mut events = Vec::new();
    for (tid, logs) in &by_task {
        // 对每个「流转到 done」，找窗口内首个后续补录（task update 或工时记录）
        let mut hits: Vec<&operation_logs::Model> = Vec::new();
        let mut done_at: Option<DateTime<Utc>> = None;
        for (idx, log) in logs.iter().enumerate() {
            if log.module != "task" || (log.action != "status_transition" && log.action != "move") {
                continue;
            }
            let Some((_, to)) = transition_pair(log) else {
                continue;
            };
            if !done_ids.contains(&to) {
                continue;
            }
            done_at = Some(log.created_at);
            for later in &logs[idx + 1..] {
                let dt = later.created_at - log.created_at;
                if dt > A9_WINDOW {
                    break;
                }
                if dt <= A9_GRACE {
                    continue; // 宽限：完成时自动落账工时与流转同事务写入
                }
                let is_fill = later.module == "work_log" || (later.module == "task" && later.action == "update");
                if is_fill {
                    hits.push(later);
                    break;
                }
            }
        }
        if hits.is_empty() {
            continue;
        }
        let t0 = done_at.unwrap_or(hits[0].created_at);
        let last = hits[hits.len() - 1];
        events.push(AnomalyEvent {
            rule: "A9",
            level: RiskLevel::Medium,
            summary: format!("标记完成后 10 分钟内又补录/修改 {} 次（顺序颠倒，先完成后补数据）", hits.len()),
            project_id: last.project_id,
            task_id: Some(*tid),
            task_key: None,
            api_key_id: None,
            key_prefix: None,
            target_id: None,
            wiki_title: None,
            window_start: t0,
            window_end: last.created_at,
            event_count: hits.len() as i64,
            sample_log_ids: hits.iter().take(20).map(|l| l.id).collect(),
        });
    }
    Ok(cap_events(events))
}

// ---------- A11：文档编辑震荡 ----------

#[derive(FromQueryResult)]
struct A11Row {
    target_id: Uuid,
    project_id: Option<Uuid>,
    bucket_start: DateTime<Utc>,
    cnt: i64,
    last_at: DateTime<Utc>,
    sample_ids: Option<String>,
}

async fn detect_a11(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    // 只数主日志（task_id IS NULL），避免 wiki fan-out 行重复计
    let (clause, mut values) = scope_clause(scope);
    let sql = format!(
        r#"SELECT target_id, project_id,
                  to_timestamp(floor(extract(epoch from created_at) / {A11_BUCKET_SECS}) * {A11_BUCKET_SECS}) AS bucket_start,
                  COUNT(*) AS cnt,
                  MAX(created_at) AS last_at,
                  array_to_string((array_agg(id ORDER BY created_at))[1:20], ',') AS sample_ids
           FROM operation_logs
           WHERE created_at >= $1 AND module = 'wiki' AND action = 'save'
                 AND task_id IS NULL AND target_id IS NOT NULL
                 AND request_source IN ('mcp', 'openapi') AND result = 'success'{clause}
           GROUP BY target_id, project_id, bucket_start
           HAVING COUNT(*) >= {A11_MIN_COUNT}
           ORDER BY last_at DESC
           LIMIT {MAX_EVENTS_PER_RULE}"#
    );
    let mut all_values = vec![Value::from(since)];
    all_values.append(&mut values);
    let rows = A11Row::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, all_values)).all(db).await?;

    Ok(rows
        .into_iter()
        .map(|r| AnomalyEvent {
            rule: "A11",
            level: RiskLevel::Medium,
            summary: format!("10 分钟内 agent 保存 {} 次（非 web 来源，疑似编辑震荡/互相覆盖）", r.cnt),
            project_id: r.project_id,
            task_id: None,
            task_key: None,
            api_key_id: None,
            key_prefix: None,
            target_id: Some(r.target_id),
            wiki_title: None,
            window_start: r.bucket_start,
            window_end: r.last_at,
            event_count: r.cnt,
            sample_log_ids: parse_sample_ids(r.sample_ids),
        })
        .collect())
}

// ---------- A12：删后重建 ----------

async fn detect_a12(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let rows = scoped_select(scope)
        .filter(operation_logs::Column::Module.eq("wiki"))
        .filter(operation_logs::Column::Action.is_in(["delete", "create"]))
        .filter(operation_logs::Column::TaskId.is_null())
        .filter(operation_logs::Column::CreatedAt.gte(since))
        .order_by_asc(operation_logs::Column::CreatedAt)
        .all(db)
        .await?;

    let mut by_project: HashMap<Uuid, Vec<&operation_logs::Model>> = HashMap::new();
    for log in &rows {
        let Some(pid) = log.project_id else { continue };
        by_project.entry(pid).or_default().push(log);
    }

    let mut events = Vec::new();
    let mut reported: HashSet<(Uuid, String)> = HashSet::new();
    for (pid, logs) in &by_project {
        let creates: Vec<&operation_logs::Model> = logs.iter().copied().filter(|l| l.action == "create").collect();
        for del in logs.iter().filter(|l| l.action == "delete") {
            let Some(title) = wiki_op_title(del) else { continue };
            let norm = normalize_title(&title);
            if norm.is_empty() || reported.contains(&(*pid, norm.clone())) {
                continue;
            }
            // 找窗口内首个同标题 create
            let hit = creates
                .iter()
                .find(|c| c.created_at > del.created_at && c.created_at - del.created_at <= A12_WINDOW && wiki_op_title(c).map(|t| normalize_title(&t)) == Some(norm.clone()));
            if let Some(c) = hit {
                reported.insert((*pid, norm));
                events.push(AnomalyEvent {
                    rule: "A12",
                    level: RiskLevel::Low,
                    summary: "10 分钟内删除后又重建同名文档（疑似建错重来或试探性行为）".into(),
                    project_id: Some(*pid),
                    task_id: None,
                    task_key: None,
                    api_key_id: None,
                    key_prefix: None,
                    target_id: c.target_id,
                    wiki_title: Some(title),
                    window_start: del.created_at,
                    window_end: c.created_at,
                    event_count: 2,
                    sample_log_ids: vec![del.id, c.id],
                });
            }
        }
    }
    Ok(cap_events(events))
}

// ---------- A13：拒绝突发（1 分钟桶直出，复用 KeyBucketRow） ----------

async fn detect_a13(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let (clause, mut values) = scope_clause(scope);
    let sql = format!(
        r#"SELECT api_key_id,
                  to_timestamp(floor(extract(epoch from created_at) / {A13_BUCKET_SECS}) * {A13_BUCKET_SECS}) AS bucket_start,
                  COUNT(*) AS cnt,
                  MAX(created_at) AS last_at,
                  array_to_string((array_agg(id ORDER BY created_at))[1:20], ',') AS sample_ids
           FROM operation_logs
           WHERE created_at >= $1 AND result = 'blocked' AND api_key_id IS NOT NULL{clause}
           GROUP BY api_key_id, bucket_start
           HAVING COUNT(*) >= {A13_MIN_COUNT}
           ORDER BY last_at DESC
           LIMIT {MAX_EVENTS_PER_RULE}"#
    );
    let mut all_values = vec![Value::from(since)];
    all_values.append(&mut values);
    let rows = KeyBucketRow::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, all_values))
        .all(db)
        .await?;

    Ok(rows
        .into_iter()
        .map(|r| key_bucket_event("A13", RiskLevel::High, format!("1 分钟内被规则拒绝 {} 次（急性拒绝突发，疑似死循环/参数错乱）", r.cnt), r))
        .collect())
}

// ---------- A14：Agent 状态 churn（10 分钟桶直出） ----------

#[derive(Debug, FromQueryResult)]
struct A14Row {
    task_id: Uuid,
    project_id: Option<Uuid>,
    bucket_start: DateTime<Utc>,
    cnt: i64,
    last_at: DateTime<Utc>,
    sample_ids: Option<String>,
}

async fn detect_a14(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    let (clause, mut values) = scope_clause(scope);
    let sql = format!(
        r#"SELECT task_id, project_id,
                  to_timestamp(floor(extract(epoch from created_at) / {A14_BUCKET_SECS}) * {A14_BUCKET_SECS}) AS bucket_start,
                  COUNT(*) AS cnt,
                  MAX(created_at) AS last_at,
                  array_to_string((array_agg(id ORDER BY created_at))[1:20], ',') AS sample_ids
           FROM operation_logs
           WHERE created_at >= $1 AND module = 'task' AND action IN ('status_transition', 'move')
                 AND task_id IS NOT NULL AND request_source IN ('mcp', 'openapi') AND result = 'success'{clause}
           GROUP BY task_id, project_id, bucket_start
           HAVING COUNT(*) >= {A14_MIN_COUNT}
           ORDER BY last_at DESC
           LIMIT {MAX_EVENTS_PER_RULE}"#
    );
    let mut all_values = vec![Value::from(since)];
    all_values.append(&mut values);
    let rows = A14Row::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, all_values)).all(db).await?;

    Ok(rows
        .into_iter()
        .map(|r| AnomalyEvent {
            rule: "A14",
            level: RiskLevel::Medium,
            summary: format!("10 分钟内 agent 对同一任务流转状态 {} 次（状态 churn，疑似反复横跳/编排混乱）", r.cnt),
            project_id: r.project_id,
            task_id: Some(r.task_id),
            task_key: None,
            api_key_id: None,
            key_prefix: None,
            target_id: None,
            wiki_title: None,
            window_start: r.bucket_start,
            window_end: r.last_at,
            event_count: r.cnt,
            sample_log_ids: parse_sample_ids(r.sample_ids),
        })
        .collect())
}

// ---------- A15：Kill Switch 激活期间仍有写操作落库 ----------

async fn detect_a15(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, sea_orm::DbErr> {
    // 平台级事件：仅全量 scope（超管 / 告警扫描器）时检测；
    // 项目管理员 scope 和按项目过滤的视图不展示平台级信号
    if scope.managed_project_ids.is_some() || scope.project_id.is_some() {
        return Ok(vec![]);
    }
    let Some(settings) = system_settings::Entity::find_by_id("singleton").one(db).await? else {
        return Ok(vec![]);
    };
    if !settings.kill_switch_active {
        return Ok(vec![]);
    }
    let Some(activated_at) = settings.kill_switch_at else {
        return Ok(vec![]);
    };

    // 只看 result='success'：被中间件挡成 503 的请求落 blocked（若有），不算绕过；
    // 宽限 10s 排除激活瞬间在飞行中的请求收尾落库
    let from = std::cmp::Ord::max(activated_at + A15_GRACE, since);
    let rows = operation_logs::Entity::find()
        .filter(operation_logs::Column::CreatedAt.gte(from))
        .filter(operation_logs::Column::Result.eq("success"))
        .order_by_asc(operation_logs::Column::CreatedAt)
        .all(db)
        .await?;
    if rows.is_empty() {
        return Ok(vec![]);
    }

    // 来源构成（web/mcp/openapi）帮助定位绕过通道
    let mut sources: HashMap<&str, i64> = HashMap::new();
    for r in &rows {
        *sources.entry(r.request_source.as_str()).or_default() += 1;
    }
    let mut pairs: Vec<_> = sources.into_iter().collect();
    pairs.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let breakdown = pairs.into_iter().map(|(s, n)| format!("{s}×{n}")).collect::<Vec<_>>().join(", ");

    let first = rows.first().expect("non-empty");
    let last = rows.last().expect("non-empty");
    Ok(vec![AnomalyEvent {
        rule: "A15",
        level: RiskLevel::Critical,
        summary: format!("Kill Switch 激活期间仍有 {} 条写操作成功落库（{}，应急切断疑似被绕过）", rows.len(), breakdown),
        project_id: None,
        task_id: None,
        task_key: None,
        api_key_id: None,
        key_prefix: None,
        target_id: None,
        wiki_title: None,
        window_start: first.created_at,
        window_end: last.created_at,
        event_count: rows.len() as i64,
        sample_log_ids: rows.iter().take(20).map(|r| r.id).collect(),
    }])
}

// ---------- 展示字段补充 ----------

async fn enrich(db: &DatabaseConnection, events: &mut [AnomalyEvent]) -> Result<(), sea_orm::DbErr> {
    let task_ids: Vec<Uuid> = events.iter().filter_map(|e| e.task_id).collect();
    if !task_ids.is_empty() {
        let key_map: HashMap<Uuid, String> = tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(task_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|t| (t.id, t.task_key))
            .collect();
        for e in events.iter_mut() {
            if let Some(tid) = e.task_id {
                e.task_key = key_map.get(&tid).cloned();
                // 补进 summary：A1/A2 的 summary 在 detect 阶段无 task_key 可用
                if let Some(key) = &e.task_key {
                    e.summary = format!("任务 {key}：{}", e.summary);
                }
            }
        }
    }

    let key_ids: Vec<Uuid> = events.iter().filter_map(|e| e.api_key_id).collect();
    if !key_ids.is_empty() {
        let prefix_map: HashMap<Uuid, String> = api_keys::Entity::find()
            .filter(api_keys::Column::Id.is_in(key_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|k| (k.id, k.key_prefix))
            .collect();
        for e in events.iter_mut() {
            if let Some(kid) = e.api_key_id {
                e.key_prefix = prefix_map.get(&kid).cloned();
                let label = e.key_prefix.as_deref().unwrap_or("未知 Key");
                e.summary = format!("API Key {label}：{}", e.summary);
            }
        }
    }

    // wiki 类事件（A11/A12）：A12 已从日志解析出标题，A11 需要查 wikis 表补
    let wiki_ids: Vec<Uuid> = events.iter().filter_map(|e| e.target_id).collect();
    if !wiki_ids.is_empty() {
        let title_map: HashMap<Uuid, String> = wikis::Entity::find()
            .filter(wikis::Column::Id.is_in(wiki_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|w| (w.id, w.title))
            .collect();
        for e in events.iter_mut() {
            if let Some(wid) = e.target_id {
                if e.wiki_title.is_none() {
                    e.wiki_title = title_map.get(&wid).cloned();
                }
                if let Some(title) = &e.wiki_title {
                    e.summary = format!("文档《{title}》：{}", e.summary);
                }
            }
        }
    }
    Ok(())
}

// ---------- 工具 ----------

/// 为原生 SQL 生成权限过滤片段；$1 固定为 since，占位符从 $2 起编。
fn scope_clause(scope: &AnomalyScope) -> (String, Vec<Value>) {
    let mut clause = String::new();
    let mut values: Vec<Value> = Vec::new();
    let mut idx = 2;

    if let Some(managed) = &scope.managed_project_ids {
        clause.push_str(&format!(" AND (actor_user_id = ${idx}"));
        values.push(scope.actor_user_id.into());
        idx += 1;
        if managed.is_empty() {
            clause.push(')');
        } else {
            let placeholders: Vec<String> = managed
                .iter()
                .map(|id| {
                    let p = format!("${idx}");
                    idx += 1;
                    values.push((*id).into());
                    p
                })
                .collect();
            clause.push_str(&format!(" OR project_id IN ({}))", placeholders.join(", ")));
        }
    }
    if let Some(pid) = scope.project_id {
        clause.push_str(&format!(" AND project_id = ${idx}"));
        values.push(pid.into());
    }
    (clause, values)
}

fn parse_sample_ids(raw: Option<String>) -> Vec<Uuid> {
    raw.map(|s| s.split(',').filter_map(|x| Uuid::parse_str(x).ok()).collect()).unwrap_or_default()
}

fn json_uuid(value: &Option<serde_json::Value>, key: &str) -> Option<Uuid> {
    Uuid::parse_str(value.as_ref()?.get(key)?.as_str()?).ok()
}
