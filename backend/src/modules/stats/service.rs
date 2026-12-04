//! 统计聚合查询：仪表盘概览 + 项目统计。
//! 全部从现有表实时计算，不写操作日志。
use chrono::{Datelike, Duration, NaiveDate, Utc};
use projecty_entity::{periods, projects, tasks};
use rust_decimal::Decimal;
use sea_orm::{ColumnTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, Statement};
use serde::Serialize;
use std::collections::HashMap;
use uuid::Uuid;

use crate::{application::authz, http::extractors::CurrentUser};

#[derive(Debug, thiserror::Error)]
pub enum StatsError {
    #[error("项目不存在")]
    NotFound,
    #[error("没有当前项目的访问权限")]
    Forbidden,
    #[error("效能数据仅项目负责人可查看")]
    EfficiencyManagerOnly,
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

#[derive(Debug, Serialize)]
pub struct Overview {
    pub project_count: u64,
    pub my_task_total: u64,
    pub my_task_pending: u64,
    pub my_task_overdue: u64,
    pub my_task_due_soon: u64,
    pub week_hours: Decimal,
    pub week_start: NaiveDate,
    pub week_end: NaiveDate,
}

#[derive(Debug, Serialize)]
pub struct ProjectSummary {
    pub project_id: Uuid,
    pub project_key: String,
    pub project_name: String,
    pub task_total: u64,
    pub task_by_status_category: HashMap<String, u64>,
    pub done_count: u64,
    pub overdue_count: u64,
    pub completion_rate: Decimal,
    pub estimated_hours_sum: Option<Decimal>,
    pub actual_hours_sum: Decimal,
    pub member_count: u64,
}

#[derive(Debug, FromQueryResult)]
struct CountRow {
    cnt: i64,
}

#[derive(Debug, FromQueryResult)]
struct DecimalRow {
    val: Option<Decimal>,
}

#[derive(Debug, FromQueryResult)]
struct CatRow {
    category: String,
    cnt: i64,
}

// ── 项目效能：周期漏斗 + 成员负载 ────────────────────────────────
// 管理者视角的两块「一眼看出问题」的统计：
//   · 周期漏斗：任务在 待处理/进行中/评审中 各停留多久(只统计已闭合段,进行中任务的
//     当前段随 now 波动,不算进去) —— 哪个环节最卡,条越长越明显;
//   · 成员负载：每人 进行中/未完成/逾期 数量 —— 谁过载谁闲置,一眼可见。

#[derive(Debug, Serialize)]
pub struct ProjectEfficiency {
    pub stage_cycle: Vec<StageCycle>,
    pub member_load: Vec<MemberLoad>,
    /// 近 12 周交付趋势:每周新增 / 完成数(管理者看「这周进来多少、产出多少」)
    pub delivery_trend: Vec<DeliveryTrend>,
    /// 缺陷质量卡:bug 统计 + 评审把关(与任务流转效率互补的质量视角)
    pub quality: ProjectQuality,
}

#[derive(Debug, Serialize)]
pub struct DeliveryTrend {
    pub week_start: NaiveDate,
    pub created: u64,
    pub done: u64,
}

// ── 缺陷质量 ─────────────────────────────────────────────────
// 设计原则：主体指标零使用习惯依赖 —— 只读 task_type/resolution/流转日志/交接单
// 这些系统原生字段，不要求团队按任何范式操作。
// 仅尾部两个分布依赖「bug 挂父任务」的挂载习惯：按交付单元是宽口径(挂任何
// 父任务都计入)，发现阶段是严口径(父任务须为链生成的「前缀 · 阶段」标题)；
// 无父 bug 占比本身作为元指标暴露挂载率，分布为空即「还没用挂载范式」的信号。

#[derive(Debug, Serialize)]
pub struct ProjectQuality {
    /// bug 总数(含子任务 bug，未删除)
    pub bug_total: u64,
    /// 当前位于完成列的 bug 数
    pub bug_done: u64,
    /// 近 12 周 bug 新增 / 关闭趋势(关闭 = 流转日志进入 done)
    pub bug_trend: Vec<BugTrend>,
    /// 平均修复周期(天)：创建 → 最后一次进入 done；None = 无样本
    pub avg_fix_days: Option<f64>,
    /// 修复周期样本数(当前 done 且有进 done 日志的 bug)
    pub fix_sample: u64,
    /// 关闭结论分布(仅当前完成列 bug 非空，见 tasks.resolution 不变式)
    pub resolution_dist: Vec<ResolutionCount>,
    /// 交接单首轮通过率：round_no=1 且已评审中 approved 占比；None = 无已评审首轮
    pub first_pass_rate: Option<f64>,
    /// 已评审的首轮交接单数(first_pass_rate 的分母，供前端判断样本可信度)
    pub handover_reviewed: u64,
    /// 重开率：曾从完成列退出的任务 / 曾进过完成列的任务（全任务口径）；None = 无任务进过完成列
    pub reopen_rate: Option<f64>,
    /// 曾进过完成列的任务数(reopen_rate 的分母;重开率是全任务通用指标,不限缺陷)
    pub ever_done: u64,
    /// 无父任务 bug 数(元指标：挂载范式使用率；与 bug_total 相除即无父率)
    pub bug_orphan: u64,
    /// 按交付单元分布(宽口径：按父任务聚合，按未关闭数降序取前 10)
    pub by_parent: Vec<ParentBugCount>,
    /// 发现阶段分布(严口径：父任务标题解析「 · 」尾段作为阶段)
    pub by_stage: Vec<StageBugCount>,
}

#[derive(Debug, Serialize)]
pub struct BugTrend {
    pub week_start: NaiveDate,
    pub opened: u64,
    pub closed: u64,
}

#[derive(Debug, Serialize)]
pub struct ResolutionCount {
    pub resolution: String,
    pub count: u64,
}

#[derive(Debug, Serialize)]
pub struct ParentBugCount {
    pub parent_id: Uuid,
    pub parent_key: String,
    pub parent_title: String,
    pub total: u64,
    pub open: u64,
}

#[derive(Debug, Serialize)]
pub struct StageBugCount {
    pub stage: String,
    pub count: u64,
}

/// 从流转日志 diff 解析 (from, to) 状态 id（audit enrich 同款：优先 *_status_id，回退 *status）。
fn parse_status_ids(diff: &Option<serde_json::Value>) -> Option<(Uuid, Uuid)> {
    let obj = diff.as_ref()?.as_object()?;
    let id = |keys: &[&str]| keys.iter().find_map(|k| obj.get(*k)).and_then(|v| v.as_str()).and_then(|s| Uuid::parse_str(s).ok());
    let from = id(&["from_status_id", "from_status"])?;
    let to = id(&["to_status_id", "to_status"])?;
    Some((from, to))
}

// ── 工作台跨项目效能总览 ────────────────────────────────────────
// 管理者看全局:所有可见项目一起聚合,回答「整体节奏、哪个项目最危险、谁在超载」。

#[derive(Debug, Serialize)]
pub struct OverviewEfficiency {
    pub project_ranks: Vec<ProjectRank>,
    pub member_load: Vec<MemberLoad>,
    pub delivery_trend: Vec<DeliveryTrend>,
}

#[derive(Debug, Serialize)]
pub struct ProjectRank {
    pub project_id: Uuid,
    pub project_key: String,
    pub project_name: String,
    pub task_total: u64,
    pub done_count: u64,
    pub completion_rate: f64,
    pub overdue: u64,
    /// 本周完成数(从流转日志进入 done 聚合)
    pub week_done: u64,
}

pub async fn overview_efficiency(db: &DatabaseConnection, u: &CurrentUser) -> Result<OverviewEfficiency, StatsError> {
    // 跨项目效能总览(项目排行/成员负载横向对比/全组织交付趋势)是管理者视角,
    // 仅系统管理员可见;项目内效能(project_efficiency)同样只对项目负责人开放。
    if !u.system_role.is_super_admin() {
        return Err(StatsError::Forbidden);
    }
    let visible: Vec<Uuid> = projects::Entity::find()
        .filter(projects::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|p| p.id)
        .collect();
    if visible.is_empty() {
        return Ok(OverviewEfficiency {
            project_ranks: Vec::new(),
            member_load: Vec::new(),
            delivery_trend: Vec::new(),
        });
    }
    let ids: sea_orm::Value = visible.clone().into();
    let now = Utc::now();
    let today = now.date_naive();
    let this_week = today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
    let weeks_ago = |w: i64| this_week - chrono::Duration::weeks(w);

    // ── 项目排行:总数 / 完成 / 逾期 ──
    #[derive(Debug, FromQueryResult)]
    struct RankRow {
        project_id: Uuid,
        total: i64,
        done_count: i64,
        overdue: i64,
    }
    let rank_rows = RankRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.project_id AS project_id, COUNT(*) AS total, COUNT(*) FILTER (WHERE ps.category = 'done') AS done_count, COUNT(*) FILTER (WHERE ps.category NOT IN ('done','canceled') AND t.due_at IS NOT NULL AND t.due_at < $2) AS overdue FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.project_id = ANY($1) AND t.parent_task_id IS NULL AND t.deleted_at IS NULL GROUP BY t.project_id",
        vec![ids.clone(), now.into()],
    ))
    .all(db)
    .await?;

    // 本周完成(按项目)
    #[derive(Debug, FromQueryResult)]
    struct WeekDoneRow {
        project_id: Uuid,
        week_done: i64,
    }
    let week_done_rows = WeekDoneRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.project_id AS project_id, COUNT(*) AS week_done FROM operation_logs ol JOIN tasks t ON t.id = ol.task_id WHERE t.project_id = ANY($1) AND ol.action IN ('status_transition','move') AND ol.result = 'success' AND COALESCE(ol.diff->>'to_status_id', ol.diff->>'to_status') IN (SELECT id::text FROM project_statuses WHERE category = 'done') AND ol.created_at >= $2 GROUP BY t.project_id",
        vec![ids.clone(), this_week.and_hms_opt(0, 0, 0).expect("valid time").into()],
    ))
    .all(db)
    .await?;
    let week_done_map: HashMap<Uuid, u64> = week_done_rows.into_iter().map(|r| (r.project_id, r.week_done.max(0) as u64)).collect();

    // 项目名/key
    let proj_names: HashMap<Uuid, (String, String)> = projects::Entity::find()
        .filter(projects::Column::Id.is_in(visible.iter().cloned().collect::<Vec<_>>()))
        .all(db)
        .await?
        .into_iter()
        .map(|p| (p.id, (p.project_key, p.name)))
        .collect();

    let mut project_ranks: Vec<ProjectRank> = rank_rows
        .into_iter()
        .map(|r| {
            let total = r.total.max(0) as u64;
            let done = r.done_count.max(0) as u64;
            ProjectRank {
                project_id: r.project_id,
                project_key: proj_names.get(&r.project_id).map(|(k, _)| k.clone()).unwrap_or_default(),
                project_name: proj_names.get(&r.project_id).map(|(_, n)| n.clone()).unwrap_or_default(),
                task_total: total,
                done_count: done,
                completion_rate: if total > 0 { (done as f64 / total as f64) * 100.0 } else { 0.0 },
                overdue: r.overdue.max(0) as u64,
                week_done: week_done_map.get(&r.project_id).copied().unwrap_or(0),
            }
        })
        .collect();
    // 最危险的排前面:逾期多 > 完成率低 > 本周完成少
    project_ranks.sort_by(|a, b| {
        b.overdue
            .cmp(&a.overdue)
            .then(a.completion_rate.partial_cmp(&b.completion_rate).unwrap_or(std::cmp::Ordering::Equal))
            .then(b.week_done.cmp(&a.week_done))
    });

    // ── 成员负载:跨全部可见项目合计 ──
    #[derive(Debug, FromQueryResult)]
    struct LoadRow {
        assignee_id: Uuid,
        in_progress: i64,
        open: i64,
        overdue: i64,
    }
    let load_rows = LoadRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.assignee_id AS assignee_id, COUNT(*) FILTER (WHERE ps.category IN ('active','review')) AS in_progress, COUNT(*) FILTER (WHERE ps.category NOT IN ('done','canceled')) AS open, COUNT(*) FILTER (WHERE ps.category NOT IN ('done','canceled') AND t.due_at IS NOT NULL AND t.due_at < $2) AS overdue FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.project_id = ANY($1) AND t.parent_task_id IS NULL AND t.deleted_at IS NULL AND t.assignee_id IS NOT NULL GROUP BY t.assignee_id",
        vec![ids.clone(), now.into()],
    ))
    .all(db)
    .await?;

    #[derive(Debug, FromQueryResult)]
    struct NameRow {
        id: Uuid,
        display_name: String,
    }
    let user_ids: Vec<Uuid> = load_rows.iter().map(|r| r.assignee_id).collect();
    let name_map: HashMap<Uuid, String> = if user_ids.is_empty() {
        HashMap::new()
    } else {
        NameRow::find_by_statement(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT id, display_name FROM users WHERE id = ANY($1)",
            vec![user_ids.into()],
        ))
        .all(db)
        .await?
        .into_iter()
        .map(|r| (r.id, r.display_name))
        .collect()
    };
    let mut member_load: Vec<MemberLoad> = load_rows
        .into_iter()
        .map(|r| MemberLoad {
            user_id: r.assignee_id,
            name: name_map.get(&r.assignee_id).cloned().unwrap_or_else(|| "未知成员".to_owned()),
            in_progress: r.in_progress.max(0) as u64,
            open: r.open.max(0) as u64,
            overdue: r.overdue.max(0) as u64,
        })
        .collect();
    member_load.sort_by(|a, b| b.in_progress.cmp(&a.in_progress).then(b.open.cmp(&a.open)));

    // ── 全局交付趋势:近 12 周,全部可见项目合并 ──
    #[derive(Debug, FromQueryResult)]
    struct TrendRow {
        week_start: NaiveDate,
        cnt: i64,
    }
    let created_rows = TrendRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT date_trunc('week', created_at)::date AS week_start, COUNT(*) AS cnt FROM tasks WHERE project_id = ANY($1) AND parent_task_id IS NULL AND deleted_at IS NULL AND created_at >= $2 GROUP BY 1",
        vec![ids.clone(), weeks_ago(11).and_hms_opt(0, 0, 0).expect("valid time").into()],
    ))
    .all(db)
    .await?;
    let done_rows = TrendRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT date_trunc('week', ol.created_at)::date AS week_start, COUNT(*) AS cnt FROM operation_logs ol JOIN tasks t ON t.id = ol.task_id WHERE t.project_id = ANY($1) AND ol.action IN ('status_transition','move') AND ol.result = 'success' AND COALESCE(ol.diff->>'to_status_id', ol.diff->>'to_status') IN (SELECT id::text FROM project_statuses WHERE category = 'done') AND ol.created_at >= $2 GROUP BY 1",
        vec![ids.clone(), weeks_ago(11).and_hms_opt(0, 0, 0).expect("valid time").into()],
    ))
    .all(db)
    .await?;
    let mut created_map: HashMap<NaiveDate, u64> = created_rows.into_iter().map(|r| (r.week_start, r.cnt.max(0) as u64)).collect();
    let mut done_map: HashMap<NaiveDate, u64> = done_rows.into_iter().map(|r| (r.week_start, r.cnt.max(0) as u64)).collect();
    let delivery_trend: Vec<DeliveryTrend> = (0..12)
        .rev()
        .map(|w| {
            let ws = weeks_ago(w);
            DeliveryTrend {
                week_start: ws,
                created: created_map.remove(&ws).unwrap_or(0),
                done: done_map.remove(&ws).unwrap_or(0),
            }
        })
        .collect();

    Ok(OverviewEfficiency {
        project_ranks,
        member_load,
        delivery_trend,
    })
}

#[derive(Debug, Serialize)]
pub struct StageCycle {
    pub category: String,
    /// 平均停留天数(该 category 所有已闭合段时长之和 / 段数)
    pub avg_days: f64,
    /// 参与统计的段数
    pub count: u64,
}

#[derive(Debug, Serialize)]
pub struct MemberLoad {
    pub user_id: Uuid,
    pub name: String,
    /// 进行中 + 评审中
    pub in_progress: u64,
    /// 未完成(非 done / canceled)
    pub open: u64,
    /// 逾期未完成
    pub overdue: u64,
}

/// 周期漏斗用的流转日志行(diff 里解析 from/to 状态 id)。
#[derive(Debug, FromQueryResult)]
struct CycleLogRow {
    task_id: Uuid,
    created_at: chrono::DateTime<Utc>,
    diff: Option<serde_json::Value>,
}

/// 每个 category 的累计停留(小时)与段数。
struct CycleAcc {
    hours: f64,
    count: u64,
}

pub async fn project_efficiency(db: &DatabaseConnection, u: &CurrentUser, project_key: &str) -> Result<ProjectEfficiency, StatsError> {
    let project = projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(StatsError::NotFound)?;

    // 效能页含逐人「成员负载 / 逾期」数据,按项目负责人视角收口;超管旁路在
    // `effective_project_role` 里。仅前端隐藏 tab 不够:URL 直访 / API 直调仍会拿到全项目成员数据。
    let role = authz::effective_project_role(db, u.system_role, u.user_id, project.id).await?;
    if !role.can_manage_project() {
        return Err(StatsError::EfficiencyManagerOnly);
    }

    // ── 周期漏斗 ──
    // 状态 id → category
    #[derive(Debug, FromQueryResult)]
    struct StatusRow {
        id: Uuid,
        category: String,
    }
    let status_rows = StatusRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT id, category FROM project_statuses WHERE project_id = $1",
        vec![project.id.into()],
    ))
    .all(db)
    .await?;
    let cat_of: HashMap<Uuid, String> = status_rows.into_iter().map(|r| (r.id, r.category)).collect();

    // 已完成任务(当前状态 done):它们是周期统计的样本,生命周期已经闭合
    #[derive(Debug, FromQueryResult)]
    struct DoneTaskRow {
        id: Uuid,
        created_at: chrono::DateTime<Utc>,
    }
    let done_tasks = DoneTaskRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.id, t.created_at FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.project_id = $1 AND t.parent_task_id IS NULL AND t.deleted_at IS NULL AND ps.category = 'done'",
        vec![project.id.into()],
    ))
    .all(db)
    .await?;

    // 项目内全部状态流转日志(status_transition 与看板 move 都会换列,都是「在哪列待了多久」的切分点)
    let cycle_logs = CycleLogRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT task_id, created_at, diff FROM operation_logs WHERE project_id = $1 AND action IN ('status_transition','move') AND result = 'success' ORDER BY task_id, created_at",
        vec![project.id.into()],
    ))
    .all(db)
    .await?;

    // 按任务分组;diff 里取 from/to status id(模块级 parse_status_ids,与缺陷质量卡共用)
    let mut logs_by_task: HashMap<Uuid, Vec<(chrono::DateTime<Utc>, Uuid, Uuid)>> = HashMap::new();
    for log in cycle_logs {
        if let Some((from, to)) = parse_status_ids(&log.diff) {
            logs_by_task.entry(log.task_id).or_default().push((log.created_at, from, to));
        }
    }

    // 每个 category:累计小时 + 段数;只统计「已离开该列」的闭合段
    let mut acc: HashMap<String, CycleAcc> = HashMap::new();
    for task in done_tasks {
        let Some(logs) = logs_by_task.get(&task.id) else { continue };
        if logs.is_empty() {
            continue;
        }
        let mut prev_time = task.created_at;
        // 初始段:创建 → 第一次流转,属于第一条日志的 from category
        let (first_t, first_from, first_to) = logs[0];
        if let Some(cat) = cat_of.get(&first_from) {
            let hours = (first_t - prev_time).num_milliseconds() as f64 / 3_600_000.0;
            if hours >= 0.0 {
                let e = acc.entry(cat.clone()).or_insert(CycleAcc { hours: 0.0, count: 0 });
                e.hours += hours;
                e.count += 1;
            }
        }
        prev_time = first_t;
        let mut prev_cat = cat_of.get(&first_to).cloned();
        for &(t, _from, to) in &logs[1..] {
            if let Some(cat) = &prev_cat {
                let hours = (t - prev_time).num_milliseconds() as f64 / 3_600_000.0;
                if hours >= 0.0 {
                    let e = acc.entry(cat.clone()).or_insert(CycleAcc { hours: 0.0, count: 0 });
                    e.hours += hours;
                    e.count += 1;
                }
            }
            prev_cat = cat_of.get(&to).cloned();
            prev_time = t;
        }
        // 最后的 done 段不计(终点无「停留」)
    }

    // 固定列序输出:待处理/进行中/评审中(其余 category 按字典序补在后面)
    let mut stage_cycle: Vec<StageCycle> = Vec::new();
    let mut order: Vec<&str> = vec!["todo", "active", "review"];
    let mut rest: Vec<&String> = acc.keys().filter(|k| !order.contains(&k.as_str())).collect();
    rest.sort();
    order.extend(rest.into_iter().map(|s| s.as_str()));
    for cat in order {
        if let Some(e) = acc.get(cat) {
            stage_cycle.push(StageCycle {
                category: cat.to_owned(),
                // 保留两位小数:不足一天的段(如演示数据几秒流转)也能看到非 0 的值,前端按 <1 天显示小时
                avg_days: if e.count > 0 { (e.hours / 24.0 / e.count as f64 * 100.0).round() / 100.0 } else { 0.0 },
                count: e.count,
            });
        }
    }

    // ── 成员负载 ──
    #[derive(Debug, FromQueryResult)]
    struct LoadRow {
        assignee_id: Uuid,
        in_progress: i64,
        open: i64,
        overdue: i64,
    }
    let now = Utc::now();
    let load_rows = LoadRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.assignee_id AS assignee_id, COUNT(*) FILTER (WHERE ps.category IN ('active','review')) AS in_progress, COUNT(*) FILTER (WHERE ps.category NOT IN ('done','canceled')) AS open, COUNT(*) FILTER (WHERE ps.category NOT IN ('done','canceled') AND t.due_at IS NOT NULL AND t.due_at < $2) AS overdue FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.project_id = $1 AND t.parent_task_id IS NULL AND t.deleted_at IS NULL AND t.assignee_id IS NOT NULL GROUP BY t.assignee_id",
        vec![project.id.into(), now.into()],
    ))
    .all(db)
    .await?;

    // 成员名
    #[derive(Debug, FromQueryResult)]
    struct NameRow {
        id: Uuid,
        display_name: String,
    }
    let user_ids: Vec<Uuid> = load_rows.iter().map(|r| r.assignee_id).collect();
    let name_map: HashMap<Uuid, String> = if user_ids.is_empty() {
        HashMap::new()
    } else {
        NameRow::find_by_statement(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT id, display_name FROM users WHERE id = ANY($1)",
            vec![user_ids.into()],
        ))
        .all(db)
        .await?
        .into_iter()
        .map(|r| (r.id, r.display_name))
        .collect()
    };

    let mut member_load: Vec<MemberLoad> = load_rows
        .into_iter()
        .map(|r| MemberLoad {
            user_id: r.assignee_id,
            name: name_map.get(&r.assignee_id).cloned().unwrap_or_else(|| "未知成员".to_owned()),
            in_progress: r.in_progress.max(0) as u64,
            open: r.open.max(0) as u64,
            overdue: r.overdue.max(0) as u64,
        })
        .collect();
    member_load.sort_by(|a, b| b.in_progress.cmp(&a.in_progress).then(b.open.cmp(&a.open)));

    // ── 交付趋势:近 12 周新增 / 完成 ──
    // 新增 = 任务创建时间按周聚合;完成 = 流转日志进入 done 状态按周聚合(任务没有 done_at 字段)。
    // 周序列补零,保证前端画图每周都有位置。
    let today = Utc::now().date_naive();
    let this_week = today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
    let weeks_ago = |w: i64| this_week - chrono::Duration::weeks(w);

    #[derive(Debug, FromQueryResult)]
    struct TrendRow {
        week_start: NaiveDate,
        cnt: i64,
    }
    let created_rows = TrendRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT date_trunc('week', created_at)::date AS week_start, COUNT(*) AS cnt FROM tasks WHERE project_id = $1 AND parent_task_id IS NULL AND deleted_at IS NULL AND created_at >= $2 GROUP BY 1",
        vec![project.id.into(), weeks_ago(11).and_hms_opt(0, 0, 0).expect("valid time").into()],
    ))
    .all(db)
    .await?;
    let done_rows = TrendRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT date_trunc('week', ol.created_at)::date AS week_start, COUNT(*) AS cnt FROM operation_logs ol JOIN tasks t ON t.id = ol.task_id WHERE t.project_id = $1 AND ol.action IN ('status_transition','move') AND ol.result = 'success' AND COALESCE(ol.diff->>'to_status_id', ol.diff->>'to_status') IN (SELECT id::text FROM project_statuses WHERE project_id = $1 AND category = 'done') AND ol.created_at >= $2 GROUP BY 1",
        vec![project.id.into(), weeks_ago(11).and_hms_opt(0, 0, 0).expect("valid time").into()],
    ))
    .all(db)
    .await?;

    let mut created_map: HashMap<NaiveDate, u64> = created_rows.into_iter().map(|r| (r.week_start, r.cnt.max(0) as u64)).collect();
    let mut done_map: HashMap<NaiveDate, u64> = done_rows.into_iter().map(|r| (r.week_start, r.cnt.max(0) as u64)).collect();
    let delivery_trend: Vec<DeliveryTrend> = (0..12)
        .rev()
        .map(|w| {
            let ws = weeks_ago(w);
            DeliveryTrend {
                week_start: ws,
                created: created_map.remove(&ws).unwrap_or(0),
                done: done_map.remove(&ws).unwrap_or(0),
            }
        })
        .collect();

    let quality = project_quality(db, project.id, &cat_of).await?;

    Ok(ProjectEfficiency {
        stage_cycle,
        member_load,
        delivery_trend,
        quality,
    })
}

/// 缺陷质量聚合（设计原则见 ProjectQuality 上方注释）。
///
/// 与周期漏斗两个口径差异，刻意为之：
///   · bug 统计**不排除子任务**——bug 主要挂在执行验证任务下当子任务，排除了就没数据；
///   · 完成时间取流转日志「最后一次进 done」而非首次——重开后再关闭，按最终关闭算修复周期。
async fn project_quality(db: &DatabaseConnection, project_id: Uuid, cat_of: &HashMap<Uuid, String>) -> Result<ProjectQuality, StatsError> {
    // ── 基础计数：总数 / 当前 done / 无父（一条出） ──
    #[derive(Debug, FromQueryResult)]
    struct BugBaseRow {
        total: i64,
        done: i64,
        orphan: i64,
    }
    let base = BugBaseRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS total, \
                COUNT(*) FILTER (WHERE ps.category = 'done') AS done, \
                COUNT(*) FILTER (WHERE t.parent_task_id IS NULL) AS orphan \
         FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id \
         WHERE t.project_id = $1 AND t.task_type = 'bug' AND t.deleted_at IS NULL",
        vec![project_id.into()],
    ))
    .one(db)
    .await?
    .expect("COUNT 聚合恒有一行");

    // ── 近 12 周趋势：新增按 created_at，关闭按进 done 日志（与交付趋势同口径，但限 bug 且含子任务） ──
    let today = Utc::now().date_naive();
    let this_week = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    let weeks_ago = |w: i64| this_week - Duration::weeks(w);
    let since = weeks_ago(11).and_hms_opt(0, 0, 0).expect("valid time");

    #[derive(Debug, FromQueryResult)]
    struct TrendRow {
        week_start: NaiveDate,
        cnt: i64,
    }
    let opened_rows = TrendRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT date_trunc('week', created_at)::date AS week_start, COUNT(*) AS cnt FROM tasks \
         WHERE project_id = $1 AND task_type = 'bug' AND deleted_at IS NULL AND created_at >= $2 GROUP BY 1",
        vec![project_id.into(), since.into()],
    ))
    .all(db)
    .await?;
    let closed_rows = TrendRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT date_trunc('week', ol.created_at)::date AS week_start, COUNT(*) AS cnt \
         FROM operation_logs ol JOIN tasks t ON t.id = ol.task_id \
         WHERE t.project_id = $1 AND t.task_type = 'bug' AND t.deleted_at IS NULL \
           AND ol.action IN ('status_transition','move') AND ol.result = 'success' \
           AND COALESCE(ol.diff->>'to_status_id', ol.diff->>'to_status') IN \
               (SELECT id::text FROM project_statuses WHERE project_id = $1 AND category = 'done') \
           AND ol.created_at >= $2 GROUP BY 1",
        vec![project_id.into(), since.into()],
    ))
    .all(db)
    .await?;
    let mut opened_map: HashMap<NaiveDate, u64> = opened_rows.into_iter().map(|r| (r.week_start, r.cnt.max(0) as u64)).collect();
    let mut closed_map: HashMap<NaiveDate, u64> = closed_rows.into_iter().map(|r| (r.week_start, r.cnt.max(0) as u64)).collect();
    let bug_trend: Vec<BugTrend> = (0..12)
        .rev()
        .map(|w| {
            let ws = weeks_ago(w);
            BugTrend {
                week_start: ws,
                opened: opened_map.remove(&ws).unwrap_or(0),
                closed: closed_map.remove(&ws).unwrap_or(0),
            }
        })
        .collect();

    // ── 修复周期(限缺陷) + 重开率(全任务):全量流转日志在 Rust 侧归并 ──
    // 重开是任何任务都可能发生的返工信号,故按全任务统计;修复周期只在缺陷视角下有「提出→关闭」语义。
    #[derive(Debug, FromQueryResult)]
    struct TaskLifecycleRow {
        id: Uuid,
        task_type: String,
        created_at: chrono::DateTime<Utc>,
        is_done: bool,
    }
    let task_rows = TaskLifecycleRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.id, t.task_type, t.created_at, (ps.category = 'done') AS is_done \
         FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id \
         WHERE t.project_id = $1 AND t.deleted_at IS NULL",
        vec![project_id.into()],
    ))
    .all(db)
    .await?;

    #[derive(Debug, FromQueryResult)]
    struct TaskLogRow {
        task_id: Uuid,
        created_at: chrono::DateTime<Utc>,
        diff: Option<serde_json::Value>,
    }
    let task_logs = TaskLogRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT ol.task_id, ol.created_at, ol.diff FROM operation_logs ol JOIN tasks t ON t.id = ol.task_id \
         WHERE t.project_id = $1 AND t.deleted_at IS NULL \
           AND ol.action IN ('status_transition','move') AND ol.result = 'success' \
         ORDER BY ol.task_id, ol.created_at",
        vec![project_id.into()],
    ))
    .all(db)
    .await?;
    let mut logs_by_task: HashMap<Uuid, Vec<(chrono::DateTime<Utc>, Uuid, Uuid)>> = HashMap::new();
    for log in task_logs {
        if let Some((from, to)) = parse_status_ids(&log.diff) {
            logs_by_task.entry(log.task_id).or_default().push((log.created_at, from, to));
        }
    }

    let mut fix_hours_total = 0.0_f64;
    let mut fix_sample = 0_u64;
    let mut ever_done = 0_u64;
    let mut reopened = 0_u64;
    for task in &task_rows {
        let logs = logs_by_task.get(&task.id);
        let entered_done_at = logs.and_then(|ls| ls.iter().rev().find_map(|(t, _from, to)| (cat_of.get(to).map(String::as_str) == Some("done")).then_some(*t)));
        // 曾进过 done = 有进 done 日志，或当前就在 done（导入/纠偏直改状态可能无日志，宁算入分母不漏分子）
        let task_ever = entered_done_at.is_some() || task.is_done;
        let mut task_reopened = false;
        if let Some(ls) = logs {
            for (_t, from, to) in ls {
                let from_done = cat_of.get(from).map(String::as_str) == Some("done");
                let to_done = cat_of.get(to).map(String::as_str) == Some("done");
                if from_done && !to_done {
                    task_reopened = true;
                }
            }
        }
        if task_ever {
            ever_done += 1;
            if task_reopened {
                reopened += 1;
            }
        }
        // 修复周期只算缺陷(生命周期已闭合且能定位关闭时间的)
        if task.task_type == "bug" && task.is_done {
            if let Some(t) = entered_done_at {
                let hours = (t - task.created_at).num_milliseconds() as f64 / 3_600_000.0;
                if hours >= 0.0 {
                    fix_hours_total += hours;
                    fix_sample += 1;
                }
            }
        }
    }

    // ── resolution 分布 ──
    #[derive(Debug, FromQueryResult)]
    struct ResolutionRow {
        resolution: Option<String>,
        cnt: i64,
    }
    let resolution_dist: Vec<ResolutionCount> = ResolutionRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT resolution, COUNT(*) AS cnt FROM tasks \
         WHERE project_id = $1 AND task_type = 'bug' AND deleted_at IS NULL AND resolution IS NOT NULL \
         GROUP BY resolution ORDER BY cnt DESC",
        vec![project_id.into()],
    ))
    .all(db)
    .await?
    .into_iter()
    .filter_map(|r| {
        r.resolution.map(|res| ResolutionCount {
            resolution: res,
            count: r.cnt.max(0) as u64,
        })
    })
    .collect();

    // ── 交接单首轮通过率 ──
    #[derive(Debug, FromQueryResult)]
    struct HandoverRow {
        reviewed: i64,
        first_pass: i64,
    }
    let handover = HandoverRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS reviewed, COUNT(*) FILTER (WHERE h.outcome = 'approved') AS first_pass \
         FROM task_handovers h JOIN tasks t ON t.id = h.task_id \
         WHERE t.project_id = $1 AND t.deleted_at IS NULL AND h.round_no = 1 AND h.outcome IS NOT NULL",
        vec![project_id.into()],
    ))
    .one(db)
    .await?
    .expect("COUNT 聚合恒有一行");

    // ── 按交付单元分布（宽口径）+ 发现阶段分布（严口径，同一份父任务聚合在 Rust 侧分流） ──
    #[derive(Debug, FromQueryResult)]
    struct ParentRow {
        parent_id: Uuid,
        parent_key: String,
        parent_title: String,
        total: i64,
        open: i64,
    }
    let parent_rows = ParentRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT p.id AS parent_id, p.task_key AS parent_key, p.title AS parent_title, \
                COUNT(*) AS total, COUNT(*) FILTER (WHERE ps.category != 'done') AS open \
         FROM tasks b \
         JOIN tasks p ON p.id = b.parent_task_id AND p.deleted_at IS NULL \
         JOIN project_statuses ps ON ps.id = b.status_id \
         WHERE b.project_id = $1 AND b.task_type = 'bug' AND b.deleted_at IS NULL AND b.parent_task_id IS NOT NULL \
         GROUP BY p.id, p.task_key, p.title",
        vec![project_id.into()],
    ))
    .all(db)
    .await?;

    // 阶段分布：链生成的「前缀 · 阶段」标题取尾段；解析不出「 · 」说明父任务不在链里，不计
    let mut stage_map: HashMap<String, u64> = HashMap::new();
    for r in &parent_rows {
        if let Some((_prefix, stage)) = r.parent_title.rsplit_once(" · ") {
            if !stage.is_empty() {
                *stage_map.entry(stage.to_owned()).or_default() += r.total.max(0) as u64;
            }
        }
    }
    let mut by_stage: Vec<StageBugCount> = stage_map.into_iter().map(|(stage, count)| StageBugCount { stage, count }).collect();
    by_stage.sort_by(|a, b| b.count.cmp(&a.count));

    let mut by_parent: Vec<ParentBugCount> = parent_rows
        .into_iter()
        .map(|r| ParentBugCount {
            parent_id: r.parent_id,
            parent_key: r.parent_key,
            parent_title: r.parent_title,
            total: r.total.max(0) as u64,
            open: r.open.max(0) as u64,
        })
        .collect();
    by_parent.sort_by(|a, b| b.open.cmp(&a.open).then(b.total.cmp(&a.total)));
    by_parent.truncate(10);

    let rate = |num: u64, den: u64| (den > 0).then(|| (num as f64 / den as f64 * 1000.0).round() / 10.0);
    Ok(ProjectQuality {
        bug_total: base.total.max(0) as u64,
        bug_done: base.done.max(0) as u64,
        bug_trend,
        avg_fix_days: (fix_sample > 0).then(|| (fix_hours_total / 24.0 / fix_sample as f64 * 100.0).round() / 100.0),
        fix_sample,
        resolution_dist,
        first_pass_rate: rate(handover.first_pass.max(0) as u64, handover.reviewed.max(0) as u64),
        handover_reviewed: handover.reviewed.max(0) as u64,
        reopen_rate: rate(reopened, ever_done),
        ever_done,
        bug_orphan: base.orphan.max(0) as u64,
        by_parent,
        by_stage,
    })
}

pub async fn overview(db: &DatabaseConnection, u: &CurrentUser) -> Result<Overview, StatsError> {
    // 项目数与项目列表同口径:超管看全部未删项目,其余看 直接成员 ∪ 部门授权
    let project_count = if u.system_role.is_super_admin() {
        projects::Entity::find().filter(projects::Column::DeletedAt.is_null()).count(db).await?
    } else {
        authz::visible_project_ids(db, u.user_id).await?.len() as u64
    };

    // 我负责的任务（非子任务、未删除）
    let my_task_total = tasks::Entity::find()
        .filter(tasks::Column::AssigneeId.eq(u.user_id))
        .filter(tasks::Column::ParentTaskId.is_null())
        .filter(tasks::Column::DeletedAt.is_null())
        .count(db)
        .await?;

    // 逾期任务数
    let now = Utc::now();
    let soon_limit = now + Duration::days(3);

    let overdue_stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) as cnt FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.assignee_id = $1 AND t.parent_task_id IS NULL AND t.deleted_at IS NULL AND t.due_at IS NOT NULL AND t.due_at < $2 AND ps.category NOT IN ('done','canceled')",
        vec![u.user_id.into(), now.into()],
    );
    let overdue_count = CountRow::find_by_statement(overdue_stmt).one(db).await?.map(|r| r.cnt as u64).unwrap_or(0);

    let due_soon_stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) as cnt FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.assignee_id = $1 AND t.parent_task_id IS NULL AND t.deleted_at IS NULL AND t.due_at IS NOT NULL AND t.due_at <= $2 AND t.due_at >= $3 AND ps.category NOT IN ('done','canceled')",
        vec![u.user_id.into(), soon_limit.into(), now.into()],
    );
    let due_soon_count = CountRow::find_by_statement(due_soon_stmt).one(db).await?.map(|r| r.cnt as u64).unwrap_or(0);

    // 本周工时
    let (week_start, week_end) = current_week_range();
    let week_hours = sum_hours_range(db, u.user_id, None, Some(week_start), Some(week_end)).await?;

    Ok(Overview {
        project_count,
        my_task_total,
        my_task_pending: my_task_total.saturating_sub(overdue_count).min(my_task_total),
        my_task_overdue: overdue_count,
        my_task_due_soon: due_soon_count,
        week_hours,
        week_start,
        week_end,
    })
}

pub async fn project_summary(db: &DatabaseConnection, u: &CurrentUser, project_key: &str) -> Result<ProjectSummary, StatsError> {
    let project = projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(StatsError::NotFound)?;

    if !authz::can_access_project(db, u.system_role, u.user_id, project.id).await? {
        return Err(StatsError::Forbidden);
    }

    let task_total = tasks::Entity::find()
        .filter(tasks::Column::ProjectId.eq(project.id))
        .filter(tasks::Column::ParentTaskId.is_null())
        .filter(tasks::Column::DeletedAt.is_null())
        .count(db)
        .await?;

    // 按 status category 聚合
    let cat_stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT ps.category, COUNT(*) as cnt FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.project_id = $1 AND t.parent_task_id IS NULL AND t.deleted_at IS NULL GROUP BY ps.category",
        vec![project.id.into()],
    );
    let cat_rows = CatRow::find_by_statement(cat_stmt).all(db).await?;
    let mut by_category: HashMap<String, u64> = HashMap::new();
    let mut done_count: u64 = 0;
    for row in cat_rows {
        let cnt = row.cnt as u64;
        by_category.insert(row.category.clone(), cnt);
        if row.category == "done" || row.category == "canceled" {
            done_count += cnt;
        }
    }

    // 逾期
    let now = Utc::now();
    let overdue_stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) as cnt FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.project_id = $1 AND t.parent_task_id IS NULL AND t.deleted_at IS NULL AND t.due_at IS NOT NULL AND t.due_at < $2 AND ps.category NOT IN ('done','canceled')",
        vec![project.id.into(), now.into()],
    );
    let overdue_count = CountRow::find_by_statement(overdue_stmt).one(db).await?.map(|r| r.cnt as u64).unwrap_or(0);

    // 完成率：保留 1 位小数并去尾随零（33.333… → 33.3，100.0 → 100），避免前端拿到无限循环小数
    let completion_rate = if task_total == 0 {
        Decimal::ZERO
    } else {
        (Decimal::from(done_count) * Decimal::from(100) / Decimal::from(task_total)).round_dp(1).normalize()
    };

    // 预估工时
    let est_stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COALESCE(SUM(estimated_hours), 0) as val FROM tasks WHERE project_id = $1 AND parent_task_id IS NULL AND deleted_at IS NULL AND estimated_hours IS NOT NULL",
        vec![project.id.into()],
    );
    let estimated_hours_sum = DecimalRow::find_by_statement(est_stmt).one(db).await?.and_then(|r| r.val);

    // 实际工时
    let actual_hours_sum = sum_hours_range(db, Uuid::nil(), Some(project.id), None, None).await?;

    // 成员数：与成员列表 / 可见项目口径同源（显式成员 ∪ 部门授权展开），避免统计偏小。
    let member_count = authz::count_effective_members(db, project.id).await?;

    Ok(ProjectSummary {
        project_id: project.id,
        project_key: project.project_key,
        project_name: project.name,
        task_total,
        task_by_status_category: by_category,
        done_count,
        overdue_count,
        completion_rate,
        estimated_hours_sum,
        actual_hours_sum,
        member_count,
    })
}

// ── 周期维度统计 ────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct PeriodSummary {
    pub period_id: Uuid,
    pub period_name: String,
    pub period_status: String,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    pub project_id: Uuid,
    pub project_key: String,
    pub project_name: String,
    /// 本周期内的任务数（通过 task_periods 关联，去重）
    pub task_total: u64,
    pub task_by_status_category: HashMap<String, u64>,
    pub done_count: u64,
    pub overdue_count: u64,
    pub completion_rate: Decimal,
    /// 预估工时：本周期任务的 estimated_hours 总和
    pub estimated_hours_sum: Option<Decimal>,
    /// 实际工时：work_logs 落在 period.start_date ~ end_date 之间，且关联任务在本周期的工时
    pub actual_hours_sum: Decimal,
}

pub async fn period_summary(db: &DatabaseConnection, u: &CurrentUser, project_key: &str, period_id: Uuid) -> Result<PeriodSummary, StatsError> {
    // 1) 找项目（复用 project_summary 的权限门槛）
    let project = projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(StatsError::NotFound)?;

    if !authz::can_access_project(db, u.system_role, u.user_id, project.id).await? {
        return Err(StatsError::Forbidden);
    }

    // 2) 找周期（必须在这个项目里）
    let period = periods::Entity::find_by_id(period_id)
        .filter(periods::Column::ProjectId.eq(project.id))
        .one(db)
        .await?
        .ok_or(StatsError::NotFound)?;

    // 所有 SQL 都加这个 JOIN —— 关键：只算 task_periods 里 period_id = 这个周期的任务
    // 同时只算顶级任务（parent_task_id IS NULL）、未删除
    let base_join = "FROM tasks t \
        JOIN task_periods tp ON tp.task_id = t.id AND tp.period_id = $1 \
        JOIN project_statuses ps ON ps.id = t.status_id \
        WHERE t.parent_task_id IS NULL AND t.deleted_at IS NULL AND t.project_id = $2";
    let params: Vec<sea_orm::Value> = vec![period.id.into(), project.id.into()];

    // 任务总数
    let task_total_stmt = Statement::from_sql_and_values(DatabaseBackend::Postgres, &format!("SELECT COUNT(*) as cnt {base_join}"), params.clone());
    let task_total = CountRow::find_by_statement(task_total_stmt).one(db).await?.map(|r| r.cnt as u64).unwrap_or(0);

    // 按 status category 聚合
    let cat_stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        &format!("SELECT ps.category, COUNT(*) as cnt {base_join} GROUP BY ps.category"),
        params.clone(),
    );
    let cat_rows = CatRow::find_by_statement(cat_stmt).all(db).await?;
    let mut by_category: HashMap<String, u64> = HashMap::new();
    let mut done_count: u64 = 0;
    for row in cat_rows {
        let cnt = row.cnt as u64;
        by_category.insert(row.category.clone(), cnt);
        if row.category == "done" || row.category == "canceled" {
            done_count += cnt;
        }
    }

    // 逾期
    let now = Utc::now();
    let overdue_stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        &format!(
            "SELECT COUNT(*) as cnt {base_join} \
            AND t.due_at IS NOT NULL AND t.due_at < $3 \
            AND ps.category NOT IN ('done','canceled')"
        ),
        [params.clone(), vec![now.into()]].concat(),
    );
    let overdue_count = CountRow::find_by_statement(overdue_stmt).one(db).await?.map(|r| r.cnt as u64).unwrap_or(0);

    let completion_rate = if task_total == 0 {
        Decimal::ZERO
    } else {
        (Decimal::from(done_count) * Decimal::from(100) / Decimal::from(task_total)).round_dp(1).normalize()
    };

    // 预估工时：本周期任务的 estimated_hours
    let est_stmt = Statement::from_sql_and_values(DatabaseBackend::Postgres, &format!("SELECT COALESCE(SUM(t.estimated_hours), 0) as val {base_join}"), params.clone());
    let estimated_hours_sum = DecimalRow::find_by_statement(est_stmt).one(db).await?.and_then(|r| r.val);

    // 实际工时：work_logs 关联到本周期任务（按 task_periods join），且 work_date 落在周期时间窗口内
    let mut actual_sql = String::from(
        "SELECT COALESCE(SUM(wl.hours), 0) as val \
        FROM work_logs wl \
        JOIN task_periods tp ON tp.task_id = wl.task_id AND tp.period_id = $1 \
        WHERE wl.deleted_at IS NULL AND wl.project_id = $2",
    );
    let mut actual_params: Vec<sea_orm::Value> = vec![period.id.into(), project.id.into()];
    // 如果周期设了起止日期，限制 work_date 在窗口内（让工时真正代表"这个周期里的产出"）
    if let (Some(start), Some(end)) = (period.start_date, period.end_date) {
        actual_sql.push_str(" AND wl.work_date >= $3 AND wl.work_date <= $4");
        actual_params.push(start.into());
        actual_params.push(end.into());
    } else if let Some(start) = period.start_date {
        actual_sql.push_str(" AND wl.work_date >= $3");
        actual_params.push(start.into());
    } else if let Some(end) = period.end_date {
        actual_sql.push_str(" AND wl.work_date <= $3");
        actual_params.push(end.into());
    }
    let actual_stmt = Statement::from_sql_and_values(DatabaseBackend::Postgres, actual_sql, actual_params);
    let actual_hours_sum = DecimalRow::find_by_statement(actual_stmt).one(db).await?.and_then(|r| r.val).unwrap_or(Decimal::ZERO);

    Ok(PeriodSummary {
        period_id: period.id,
        period_name: period.name,
        period_status: period.status,
        start_date: period.start_date,
        end_date: period.end_date,
        project_id: project.id,
        project_key: project.project_key,
        project_name: project.name,
        task_total,
        task_by_status_category: by_category,
        done_count,
        overdue_count,
        completion_rate,
        estimated_hours_sum,
        actual_hours_sum,
    })
}

// ---- helpers ----

fn current_week_range() -> (NaiveDate, NaiveDate) {
    let today = Utc::now().date_naive();
    let weekday = today.weekday().num_days_from_monday() as i64;
    let start = today - Duration::days(weekday);
    let end = start + Duration::days(6);
    (start, end)
}

async fn sum_hours_range(db: &DatabaseConnection, user_id: Uuid, project_id: Option<Uuid>, date_from: Option<NaiveDate>, date_to: Option<NaiveDate>) -> Result<Decimal, StatsError> {
    let mut sql = String::from("SELECT COALESCE(SUM(hours), 0) as val FROM work_logs WHERE deleted_at IS NULL");
    let mut vals: Vec<sea_orm::Value> = Vec::new();
    if user_id != Uuid::nil() {
        sql.push_str(" AND user_id = $");
        sql.push_str(&(vals.len() + 1).to_string());
        vals.push(user_id.into());
    }
    if let Some(pid) = project_id {
        sql.push_str(" AND project_id = $");
        sql.push_str(&(vals.len() + 1).to_string());
        vals.push(pid.into());
    }
    if let Some(from) = date_from {
        sql.push_str(" AND work_date >= $");
        sql.push_str(&(vals.len() + 1).to_string());
        vals.push(from.into());
    }
    if let Some(to) = date_to {
        sql.push_str(" AND work_date <= $");
        sql.push_str(&(vals.len() + 1).to_string());
        vals.push(to.into());
    }
    let stmt = Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, vals);
    Ok(DecimalRow::find_by_statement(stmt).one(db).await?.and_then(|r| r.val).unwrap_or(Decimal::ZERO))
}
