//! 操作日志查询和不脱敏 CSV 导出服务。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::risk;

pub use super::anomalies::{AnomalyListResponse, AnomalyQuery};

use chrono::{DateTime, Utc};
use projecty_entity::{api_keys, custom_field_definitions, departments, milestones, operation_logs, periods, project_members, project_statuses, projects, system_settings, tasks, users, work_logs};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    application::authz,
    http::extractors::CurrentUser,
    modules::tasks::service::{self, TaskView, TransitionTaskRequest},
};

const EXPORT_BATCH_SIZE: u64 = 5_000;

#[derive(Debug, thiserror::Error)]
pub enum AuditError {
    #[error("日志不存在")]
    NotFound,
    #[error("没有查看当前项目日志的权限")]
    Forbidden,
    #[error("只有超级管理员可以导出全局操作日志")]
    SuperAdminRequired,
    #[error("不满足纠偏前置条件: {0}")]
    PreconditionFailed(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    /// 精确匹配日志 id。告警通知（risk_alert）深链用：H 系列告警由单条日志触发，
    /// 前端 `?log=<id>` 拉这一条直接开详情。
    pub id: Option<Uuid>,
    /// 关键词:模糊匹配 摘要 / 动作 / 模块 / 目标类型(前端 filterParams 传 `q`)
    pub q: Option<String>,
    /// 精确匹配模块,取值来自 logs/facets
    pub module: Option<String>,
    /// 精确匹配动作,取值来自 logs/facets
    pub action: Option<String>,
    /// 精确匹配目标类型,取值来自 logs/facets
    pub target_type: Option<String>,
    pub request_source: Option<String>,
    pub actor_user_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    /// 精确匹配任务。审计页「异常事件 → 查看关联日志」跳转按 task 维度过滤（docs/18 §4）。
    pub task_id: Option<Uuid>,
    /// 精确匹配 API Key。同上：A4/A5/A8/A13 等 api_key 维度异常事件的关联日志靠它定位。
    pub api_key_id: Option<Uuid>,
    /// 精确匹配请求 id（与响应头 `x-request-id`、访问日志同值）。
    /// 用户报障给一个请求号时，用它把「这一次请求写下的全部审计记录」一次捞出来。
    pub request_id: Option<String>,
    /// 时间窗下界（RFC3339，如 `2026-10-03T16:00:00Z`）。audit 页「Agent 活动」tab 的时间筛选靠它。
    pub since: Option<DateTime<Utc>>,
    /// 时间窗上界，一般不用传（默认到现在）。
    pub until: Option<DateTime<Utc>>,
}

impl AuditQuery {
    fn normalized(&self) -> (u64, u64) {
        (self.page.unwrap_or(1).max(1), self.page_size.unwrap_or(50).clamp(1, 100))
    }

    /// 关键词模糊 + 模块/动作/目标类型精确过滤（project/task/admin 三个日志查询共用，
    /// 前端 filterParams 三个接口都会带上这几个参数）。与 apply_time_range 同一原则：
    /// 传了参数就必须生效，「静默忽略」比不支持更糟。
    /// ⚠️ 这四个字段曾经「前端有筛选 UI、后端 struct 没有」，serde 静默丢弃未知参数，
    /// 筛选多年形同虚设 —— 和 AuditListResponse.total 注释记录的是同一类前后端静默漂移。
    /// 新增筛选参数时前后端必须一起改。
    fn apply_filters(&self, mut select: sea_orm::Select<operation_logs::Entity>) -> sea_orm::Select<operation_logs::Entity> {
        use sea_orm::ExprTrait;

        if let Some(id) = self.id {
            select = select.filter(operation_logs::Column::Id.eq(id));
        }
        if let Some(q) = self.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            // 与 search/service.rs 同款:%q% LIKE,通配符不转义(仓库惯例)
            let pattern = format!("%{q}%");
            select = select.filter(
                operation_logs::Column::Summary
                    .like(&pattern)
                    .or(operation_logs::Column::Action.like(&pattern))
                    .or(operation_logs::Column::Module.like(&pattern))
                    .or(operation_logs::Column::TargetType.like(&pattern))
                    // 用户常常直接把响应头里的 request id 粘进搜索框，这里一并匹配。
                    .or(operation_logs::Column::RequestId.like(&pattern)),
            );
        }
        if let Some(request_id) = self.request_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
            select = select.filter(operation_logs::Column::RequestId.eq(request_id));
        }
        if let Some(module) = &self.module {
            select = select.filter(operation_logs::Column::Module.eq(module));
        }
        if let Some(action) = &self.action {
            select = select.filter(operation_logs::Column::Action.eq(action));
        }
        if let Some(target_type) = &self.target_type {
            select = select.filter(operation_logs::Column::TargetType.eq(target_type));
        }
        if let Some(task_id) = self.task_id {
            select = select.filter(operation_logs::Column::TaskId.eq(task_id));
        }
        if let Some(api_key_id) = self.api_key_id {
            select = select.filter(operation_logs::Column::ApiKeyId.eq(api_key_id));
        }
        select
    }

    /// 时间窗过滤。三个日志查询（project/task/admin）共用：
    /// 传了参数就必须生效，「静默忽略」比不支持更糟 —— 用户会以为自己看到的就是筛选后的。
    fn apply_time_range(&self, mut select: sea_orm::Select<operation_logs::Entity>) -> sea_orm::Select<operation_logs::Entity> {
        if let Some(since) = self.since {
            select = select.filter(operation_logs::Column::CreatedAt.gte(since));
        }
        if let Some(until) = self.until {
            select = select.filter(operation_logs::Column::CreatedAt.lte(until));
        }
        select
    }
}

#[derive(Debug, Serialize)]
pub struct OperationLogView {
    // === 原有字段 ===
    pub id: Uuid,
    pub actor_user_id: Uuid,
    pub module: String,
    pub action: String,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub target_type: String,
    pub target_id: Option<Uuid>,
    pub summary: String,
    pub diff: Option<Value>,
    pub snapshot: Option<Value>,
    pub request_source: String,
    pub api_key_id: Option<Uuid>,
    pub input_snapshot: Option<Value>,
    pub output_snapshot: Option<Value>,
    pub agent_info: Option<Value>,
    /// 执行结果: success / blocked（三期-a，前端据此显示「被规则拒绝」徽标）
    pub result: String,
    pub review_status: String,
    pub review_note: Option<String>,
    pub reviewed_by: Option<Uuid>,
    pub reviewed_at: Option<DateTime<Utc>>,
    /// 产生这条日志的 HTTP 请求 id（历史数据为 null）
    pub request_id: Option<String>,
    pub created_at: DateTime<Utc>,

    // === 新增 humanize 字段 ===
    pub actor_name: String,
    pub project_name: Option<String>,
    /// 项目短键（`projects.project_key`）—— 界面拼「跳到项目页」链接用。
    /// ⚠️ 项目页路由 `/projects/<projectKey>` 只认**短键**，拿 uuid 过去是 404。
    pub project_key: Option<String>,
    pub task_key: Option<String>,
    pub task_title: Option<String>,
    pub from_status_name: Option<String>,
    pub to_status_name: Option<String>,
    pub assignee_name: Option<String>,
    /// 纠偏操作人显示名(reviewed_by 的 resolve 结果)
    pub reviewed_by_name: Option<String>,
    pub human_summary: String,
    /// 可读变更明细(读取时 resolve,新老数据同样生效);空数组 = 无 diff 或 diff 全是嵌套对象
    pub diff_display: Vec<DiffDisplayItem>,

    // === 静态高风险标记（docs/14 §2，查询时实时计算） ===
    pub risk_flags: Vec<risk::RiskFlag>,
}

#[derive(Debug, Serialize)]
pub struct AuditListResponse {
    pub items: Vec<OperationLogView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    /// 满足筛选条件的**总数**(不受分页影响)。
    /// ⚠️ 2026-10-03 之前这里**没有 total**,而 `types.ts` 的 `AuditListResponse` 声明了
    /// `total: number`、audit 页也渲染了 `共 {total} 条` —— 于是那一行永远是空的
    /// (`total = response.data.total` 拿到 undefined)。两端各自都「自洽」:
    /// 前端读的是响应 JSON 里的字段,不是这个 Rust 结构体,TS 编译期对不上也报不出来。
    /// 只有把两边并排看才发现。加字段时必须同步改下面三个构造函数,少一个就编译不过。
    pub total: u64,
}

/// 一条可读的变更明细:字段中文名 + 已 resolve 的值(状态/用户/任务/里程碑/周期/部门/自定义字段名)。
/// 由 enrich 管道在读取时生成,前端(任务活动流、审计详情)直接渲染,不再各自解析 diff 原始 JSON。
/// 嵌套大对象(规则矩阵、rule_update 的 old/new 等)不进这里,留在「高级详情」看原始 JSON。
/// Clone + Deserialize：L2 审批单（pending_change）把它整体存进 DB JSON、读出渲染。
#[derive(Debug, Serialize, Clone, Deserialize)]
pub struct DiffDisplayItem {
    pub label: String,
    pub value: String,
}

pub async fn project_logs(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, query: &AuditQuery) -> Result<AuditListResponse, AuditError> {
    let project = find_project(db, project_key).await?;
    require_project_read(db, current_user, project.id).await?;
    let (page, page_size) = query.normalized();
    let mut select = operation_logs::Entity::find().filter(operation_logs::Column::ProjectId.eq(project.id));
    if let Some(src) = &query.request_source {
        select = select.filter(operation_logs::Column::RequestSource.eq(src));
    }
    select = query.apply_filters(select);
    select = query.apply_time_range(select);
    // ⚠️ 总数必须在 `.offset()`/`.limit()` **之前**算 —— 之后算出来的只是本页条数。
    let total = select.clone().count(db).await?;
    let mut rows = select
        .order_by_desc(operation_logs::Column::CreatedAt)
        .order_by_desc(operation_logs::Column::Id)
        .offset((page - 1) * page_size)
        .limit(page_size + 1)
        .all(db)
        .await?;
    let has_more = rows.len() > page_size as usize;
    rows.truncate(page_size as usize);
    let items = enrich_logs(db, rows).await?;
    Ok(AuditListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 筛选项 facet:取值 + 命中条数,筛选下拉展示「值 · 计数」用
#[derive(Debug, Serialize)]
pub struct AuditFacet {
    pub value: String,
    pub count: u64,
}

#[derive(Debug, Serialize)]
pub struct AuditFacetsResponse {
    pub modules: Vec<AuditFacet>,
    pub actions: Vec<AuditFacet>,
    pub target_types: Vec<AuditFacet>,
}

/// 项目日志的筛选项聚合（模块/动作/目标类型去重 + 计数），前端 logs 页三个筛选下拉的选项来源。
/// 只取三列内存聚合，与 admin_logs_stats 的计数风格一致；单项目日志量有限，不做 SQL group by。
pub async fn project_log_facets(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<AuditFacetsResponse, AuditError> {
    let project = find_project(db, project_key).await?;
    require_project_read(db, current_user, project.id).await?;
    let rows: Vec<(String, String, String)> = operation_logs::Entity::find()
        .filter(operation_logs::Column::ProjectId.eq(project.id))
        .select_only()
        .column(operation_logs::Column::Module)
        .column(operation_logs::Column::Action)
        .column(operation_logs::Column::TargetType)
        .into_tuple()
        .all(db)
        .await?;
    let mut modules: BTreeMap<String, u64> = BTreeMap::new();
    let mut actions: BTreeMap<String, u64> = BTreeMap::new();
    let mut target_types: BTreeMap<String, u64> = BTreeMap::new();
    for (module, action, target_type) in rows {
        *modules.entry(module).or_insert(0) += 1;
        *actions.entry(action).or_insert(0) += 1;
        *target_types.entry(target_type).or_insert(0) += 1;
    }
    // 计数降序、同计数按值字典序:高频选项在下拉里靠前
    let to_facets = |map: BTreeMap<String, u64>| {
        let mut facets: Vec<AuditFacet> = map.into_iter().map(|(value, count)| AuditFacet { value, count }).collect();
        facets.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
        facets
    };
    Ok(AuditFacetsResponse {
        modules: to_facets(modules),
        actions: to_facets(actions),
        target_types: to_facets(target_types),
    })
}

pub async fn task_logs(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, query: &AuditQuery) -> Result<AuditListResponse, AuditError> {
    let task = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(task_key)).one(db).await?.ok_or(AuditError::NotFound)?;
    require_project_read(db, current_user, task.project_id).await?;
    let (page, page_size) = query.normalized();
    let mut select = operation_logs::Entity::find().filter(operation_logs::Column::TaskId.eq(task.id));
    if let Some(src) = &query.request_source {
        select = select.filter(operation_logs::Column::RequestSource.eq(src));
    }
    select = query.apply_filters(select);
    select = query.apply_time_range(select);
    // ⚠️ 总数必须在 `.offset()`/`.limit()` **之前**算 —— 之后算出来的只是本页条数。
    let total = select.clone().count(db).await?;
    let mut rows = select
        .order_by_desc(operation_logs::Column::CreatedAt)
        .order_by_desc(operation_logs::Column::Id)
        .offset((page - 1) * page_size)
        .limit(page_size + 1)
        .all(db)
        .await?;
    let has_more = rows.len() > page_size as usize;
    rows.truncate(page_size as usize);
    let items = enrich_logs(db, rows).await?;
    Ok(AuditListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

pub async fn admin_logs(db: &DatabaseConnection, current_user: &CurrentUser, query: &AuditQuery) -> Result<AuditListResponse, AuditError> {
    use sea_orm::ExprTrait;

    let (page, page_size) = query.normalized();
    let mut select = operation_logs::Entity::find();

    // 权限 scope: super_admin 看全量, 非 super_admin 看 自己 OR 自己是 manager 的项目内
    if !current_user.system_role.is_super_admin() {
        let managed_project_ids = project_members::Entity::find()
            .filter(project_members::Column::UserId.eq(current_user.user_id))
            .filter(project_members::Column::Role.eq("manager"))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|m| m.project_id)
            .collect::<Vec<_>>();

        select = select.filter(
            operation_logs::Column::ActorUserId
                .eq(current_user.user_id)
                .or(operation_logs::Column::ProjectId.is_in(managed_project_ids)),
        );
    }

    // 用户显式筛选
    if let Some(src) = &query.request_source {
        select = select.filter(operation_logs::Column::RequestSource.eq(src));
    }
    if let Some(uid) = query.actor_user_id {
        select = select.filter(operation_logs::Column::ActorUserId.eq(uid));
    }
    if let Some(pid) = query.project_id {
        select = select.filter(operation_logs::Column::ProjectId.eq(pid));
    }
    select = query.apply_filters(select);
    select = query.apply_time_range(select);

    // ⚠️ 总数必须在 `.offset()`/`.limit()` **之前**算 —— 之后算出来的只是本页条数。
    let total = select.clone().count(db).await?;
    let mut rows = select
        .order_by_desc(operation_logs::Column::CreatedAt)
        .order_by_desc(operation_logs::Column::Id)
        .offset((page - 1) * page_size)
        .limit(page_size + 1)
        .all(db)
        .await?;
    let has_more = rows.len() > page_size as usize;
    rows.truncate(page_size as usize);
    let items = enrich_logs(db, rows).await?;
    Ok(AuditListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 异常事件聚合（docs/14 §5.3，一期 A1/A2/A4/A5）。权限 scope 与 admin_logs 一致。
pub async fn admin_log_anomalies(db: &DatabaseConnection, current_user: &CurrentUser, query: &AnomalyQuery) -> Result<AnomalyListResponse, AuditError> {
    let managed_project_ids = if current_user.system_role.is_super_admin() {
        None
    } else {
        Some(
            project_members::Entity::find()
                .filter(project_members::Column::UserId.eq(current_user.user_id))
                .filter(project_members::Column::Role.eq("manager"))
                .filter(project_members::Column::RevokedAt.is_null())
                .all(db)
                .await?
                .into_iter()
                .map(|m| m.project_id)
                .collect::<Vec<_>>(),
        )
    };
    let until = Utc::now();
    let since = until - query.parsed_window();
    let scope = super::anomalies::AnomalyScope {
        actor_user_id: current_user.user_id,
        managed_project_ids,
        project_id: query.project_id,
    };
    let items = super::anomalies::detect(db, &scope, since).await?;
    Ok(AnomalyListResponse { items, since, until })
}

/// Kill Switch 状态 (审计完整性 hash 链已移除, 仅保留 Kill Switch 一个维度)。
pub async fn admin_audit_integrity(db: &DatabaseConnection) -> Result<Value, AuditError> {
    let settings = system_settings::Entity::find_by_id("singleton").one(db).await.ok().flatten();
    let kill_active = settings.as_ref().map(|s| s.kill_switch_active).unwrap_or(false);
    let integrity_level = if kill_active { "warn" } else { "ok" };
    Ok(json!({
        "kill_switch_active": kill_active,
        "integrity_level": integrity_level,
    }))
}

#[derive(Debug, Serialize)]
pub struct AuditApiKeyStat {
    pub api_key_id: Option<Uuid>,
    pub key_prefix: Option<String>,
    pub call_count: u64,
    pub module_distribution: Value,
    pub last_call_at: Option<DateTime<Utc>>,
}

/// 对日志逐行跑静态规则，按该行命中 flag 的**最高等级**归桶。
///
/// 只统计 high / critical：Low / Medium 的行**不产生桶**。
/// 返回值：(high 总数, critical 总数, project_id -> (high 数, critical 数))，
/// `None` 键代表未关联项目的日志。
///
/// ⚠️ 回归点（2026-10-02 实测）：桶原来是在 `match` **之前**用 `or_default()` 建的，
/// 于是「最高等级只到 Medium」的行也会留下一个 `(0, 0)` 空桶 ——
/// 统计接口按计数排序取 TOP3 时，就混进了一行没有数字的
/// `{project_id: null, project_name: "未关联项目", high: 0, critical: 0}`。
/// 而 Medium 规则里 `auth/api_key_revoked`、`users/create`、`project/member_revoke`
/// 的 `project_id` 本来就是 `None`，所以那行恰好显示成「未关联项目」。
/// 现在空桶结构上不可能出现：**entry 只在确认 High/Critical 之后才建**。
fn bucket_risk_counts(rows: &[operation_logs::Model], ctx: &risk::RiskContext<'_>, ignores: &super::rule_ignores::IgnoreSet) -> (u64, u64, BTreeMap<Option<Uuid>, (u64, u64)>) {
    let mut high_total: u64 = 0;
    let mut critical_total: u64 = 0;
    let mut project_risk_counts: BTreeMap<Option<Uuid>, (u64, u64)> = BTreeMap::new();
    for row in rows {
        // 忽略的规则不进「高风险项目」统计卡（与异常列表口径一致）
        let flags: Vec<risk::RiskFlag> = risk::evaluate(row, ctx).into_iter().filter(|f| !ignores.is_ignored(f.rule, row.project_id)).collect();
        let Some(max_level) = flags.iter().map(|f| f.level).max() else {
            continue;
        };
        match max_level {
            risk::RiskLevel::Critical => {
                critical_total += 1;
                project_risk_counts.entry(row.project_id).or_default().1 += 1;
            }
            risk::RiskLevel::High => {
                high_total += 1;
                project_risk_counts.entry(row.project_id).or_default().0 += 1;
            }
            risk::RiskLevel::Low | risk::RiskLevel::Medium => {}
        }
    }
    (high_total, critical_total, project_risk_counts)
}

pub async fn admin_logs_stats(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<Value, AuditError> {
    use sea_orm::ExprTrait;

    // 权限 scope: super_admin 看全量, 非 super_admin 看 自己 OR 自己是 manager 的项目内
    let is_super_admin = current_user.system_role.is_super_admin();
    let managed_project_ids = if is_super_admin {
        Vec::new()
    } else {
        project_members::Entity::find()
            .filter(project_members::Column::UserId.eq(current_user.user_id))
            .filter(project_members::Column::Role.eq("manager"))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|m| m.project_id)
            .collect::<Vec<_>>()
    };

    let apply_scope = |mut q: sea_orm::Select<operation_logs::Entity>| -> sea_orm::Select<operation_logs::Entity> {
        if !is_super_admin {
            q = q.filter(
                operation_logs::Column::ActorUserId
                    .eq(current_user.user_id)
                    .or(operation_logs::Column::ProjectId.is_in(managed_project_ids.clone())),
            );
        }
        q
    };

    // 今日起始时间 (UTC 零点)
    let today_start = {
        let now = Utc::now();
        let date = now.date_naive();
        date.and_hms_opt(0, 0, 0).unwrap_or(now.naive_utc()).and_utc()
    };

    // 三期-a：stats 只统计执行成功的操作（blocked 拒绝不计入调用量）
    let today_rows = apply_scope(operation_logs::Entity::find())
        .filter(operation_logs::Column::Result.eq("success"))
        .filter(operation_logs::Column::CreatedAt.gte(today_start))
        .all(db)
        .await?;

    let today_total = today_rows.len() as u64;
    let today_mcp = today_rows.iter().filter(|r| r.request_source == "mcp" || r.request_source == "openapi").count() as u64;

    // 按 module 分组统计 top_modules
    let mut module_counts: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    for row in &today_rows {
        *module_counts.entry(row.module.clone()).or_insert(0) += 1;
    }
    let mut module_vec: Vec<(String, u64)> = module_counts.into_iter().collect();
    module_vec.sort_by_key(|b| std::cmp::Reverse(b.1));
    let top_modules: Vec<Value> = module_vec.into_iter().take(10).map(|(module, count)| json!({ "module": module, "count": count })).collect();

    // 按 api_key_id 分组统计调用详情
    let mut api_key_groups: std::collections::BTreeMap<Option<Uuid>, Vec<&operation_logs::Model>> = std::collections::BTreeMap::new();
    for row in &today_rows {
        api_key_groups.entry(row.api_key_id).or_default().push(row);
    }

    // 收集所有涉及的 api_key_id 去查 key_prefix
    let api_key_ids: Vec<Uuid> = api_key_groups.keys().filter_map(|k| *k).collect();
    let key_prefix_map: std::collections::HashMap<Uuid, String> = if api_key_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        api_keys::Entity::find()
            .filter(api_keys::Column::Id.is_in(api_key_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|k| (k.id, k.key_prefix))
            .collect()
    };

    let mut active_api_keys: Vec<AuditApiKeyStat> = api_key_groups
        .into_iter()
        .filter_map(|(api_key_id, rows)| {
            api_key_id?;
            let call_count = rows.len() as u64;
            let key_prefix = api_key_id.and_then(|id| key_prefix_map.get(&id).cloned());

            let mut module_dist: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
            let mut last_call: Option<DateTime<Utc>> = None;
            for row in rows {
                *module_dist.entry(row.module.clone()).or_insert(0) += 1;
                if last_call.is_none_or(|lc| row.created_at > lc) {
                    last_call = Some(row.created_at);
                }
            }
            let mut module_map = serde_json::Map::new();
            for (k, v) in module_dist {
                module_map.insert(k, json!(v));
            }
            let module_distribution = Value::Object(module_map);

            Some(AuditApiKeyStat {
                api_key_id,
                key_prefix,
                call_count,
                module_distribution,
                last_call_at: last_call,
            })
        })
        .collect();
    active_api_keys.sort_by_key(|b| std::cmp::Reverse(b.call_count));

    // 异常检测: MCP 调用占比过高
    let mcp_ratio = if today_total > 0 { today_mcp as f64 / today_total as f64 } else { 0.0 };
    let anomaly_flags = json!({
        "high_mcp_ratio": mcp_ratio > 0.8,
        "mcp_ratio": mcp_ratio,
        "no_api_key_activity": today_total > 0 && active_api_keys.is_empty(),
    });

    // 风险汇总（docs/14 §5.4，替换原 high_risk_projects 口径）：
    // 对今日 scope 内日志逐行跑静态规则，按行命中 flag 的最高等级归桶，
    // 仅统计 high/critical，按项目聚合并取 TOP3。
    let (status_categories, status_orders, member_roles, tasks_with_worklogs) = build_risk_maps(db, &today_rows).await?;
    let risk_ctx = risk::RiskContext {
        status_categories: &status_categories,
        status_orders: &status_orders,
        member_roles: &member_roles,
        tasks_with_worklogs: &tasks_with_worklogs,
    };
    let ignores = super::rule_ignores::load_ignores(db).await?;
    let (high_total, critical_total, project_risk_counts) = bucket_risk_counts(&today_rows, &risk_ctx, &ignores);
    let pids: Vec<Uuid> = project_risk_counts.keys().filter_map(|k| *k).collect();
    let pname_map: HashMap<Uuid, String> = if pids.is_empty() {
        HashMap::new()
    } else {
        projects::Entity::find()
            .filter(projects::Column::Id.is_in(pids))
            .all(db)
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect()
    };
    let mut risk_vec: Vec<_> = project_risk_counts.into_iter().collect();
    risk_vec.sort_by(|a, b| b.1.1.cmp(&a.1.1).then(b.1.0.cmp(&a.1.0)));
    let top_projects: Vec<Value> = risk_vec
        .into_iter()
        .take(3)
        .map(|(pid, (high, critical))| {
            json!({
                "project_id": pid,
                "project_name": pid
                    .and_then(|id| pname_map.get(&id).cloned())
                    .unwrap_or_else(|| "未关联项目".to_string()),
                "high_count": high,
                "critical_count": critical,
            })
        })
        .collect();
    let risk_summary = json!({
        "high_count": high_total,
        "critical_count": critical_total,
        "top_projects": top_projects,
    });

    // 待 review (flagged) 计数: 全 scope 不限今日
    let flagged_count = apply_scope(operation_logs::Entity::find()).filter(operation_logs::Column::ReviewStatus.eq("flagged")).count(db).await?;

    Ok(json!({
        "today_total": today_total,
        "today_mcp": today_mcp,
        "top_modules": top_modules,
        "active_api_keys": active_api_keys,
        "anomaly_flags": anomaly_flags,
        "risk_summary": risk_summary,
        "flagged_count": flagged_count as u64,
    }))
}

pub async fn export_project_logs(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<String, AuditError> {
    let project = find_project(db, project_key).await?;
    require_project_export(db, current_user, project.id).await?;
    let (csv, exported_rows) = export_csv(
        operation_logs::Entity::find()
            .filter(operation_logs::Column::ProjectId.eq(project.id))
            .order_by_asc(operation_logs::Column::CreatedAt)
            .order_by_asc(operation_logs::Column::Id),
        db,
    )
    .await?;
    write_export_log(
        db,
        current_user,
        Some(project.id),
        None,
        "project_logs_export",
        format!("导出项目 {} 操作日志", project.project_key),
        exported_rows,
        None,
    )
    .await?;
    Ok(csv)
}

pub async fn export_task_logs(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<String, AuditError> {
    let task = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(task_key)).one(db).await?.ok_or(AuditError::NotFound)?;
    require_project_export(db, current_user, task.project_id).await?;
    let (csv, exported_rows) = export_csv(
        operation_logs::Entity::find()
            .filter(operation_logs::Column::TaskId.eq(task.id))
            .order_by_asc(operation_logs::Column::CreatedAt)
            .order_by_asc(operation_logs::Column::Id),
        db,
    )
    .await?;
    write_export_log(
        db,
        current_user,
        Some(task.project_id),
        Some(task.id),
        "task_logs_export",
        format!("导出任务 {} 操作日志", task.task_key),
        exported_rows,
        None,
    )
    .await?;
    Ok(csv)
}

pub async fn export_admin_logs(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<String, AuditError> {
    authz::require_super_admin(current_user.system_role).map_err(|_| AuditError::SuperAdminRequired)?;
    let (csv, exported_rows) = export_csv(
        operation_logs::Entity::find().order_by_asc(operation_logs::Column::CreatedAt).order_by_asc(operation_logs::Column::Id),
        db,
    )
    .await?;
    write_export_log(db, current_user, None, None, "admin_logs_export", "导出全局操作日志".to_owned(), exported_rows, None).await?;
    Ok(csv)
}

/// 项目导出需要管理权限:判定统一走 `authz`。
async fn require_project_export(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<(), AuditError> {
    let role = authz::effective_project_role(db, current_user.system_role, current_user.user_id, project_id).await?;
    authz::require_project_manager(role).map_err(|_| AuditError::Forbidden)
}

async fn require_project_read(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<(), AuditError> {
    let role = authz::effective_project_role(db, current_user.system_role, current_user.user_id, project_id).await?;
    authz::require_project_read(role).map_err(|_| AuditError::Forbidden)
}

async fn find_project(db: &DatabaseConnection, project_key: &str) -> Result<projects::Model, AuditError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(AuditError::NotFound)
}

async fn export_csv<S>(query: sea_orm::Select<S>, db: &DatabaseConnection) -> Result<(String, usize), AuditError>
where
    S: sea_orm::EntityTrait<Model = operation_logs::Model>,
{
    // request_id 追加在**最后**：已有列的位置是导出方的隐式契约，新列不插队。
    let mut csv = String::from("id,actor_user_id,module,action,project_id,task_id,target_type,target_id,summary,diff,snapshot,request_source,api_key_id,agent_info,result,created_at,request_id\n");
    let mut offset = 0;
    let mut exported_rows = 0;
    loop {
        let rows = query.clone().offset(offset).limit(EXPORT_BATCH_SIZE).all(db).await?;
        if rows.is_empty() {
            break;
        }
        let row_count = rows.len();
        for row in rows {
            let view: OperationLogView = row.into();
            csv.push_str(
                &[
                    view.id.to_string(),
                    view.actor_user_id.to_string(),
                    view.module,
                    view.action,
                    view.project_id.map(|value| value.to_string()).unwrap_or_default(),
                    view.task_id.map(|value| value.to_string()).unwrap_or_default(),
                    view.target_type,
                    view.target_id.map(|value| value.to_string()).unwrap_or_default(),
                    view.summary,
                    view.diff.map(|value| value.to_string()).unwrap_or_default(),
                    view.snapshot.map(|value| value.to_string()).unwrap_or_default(),
                    view.request_source,
                    view.api_key_id.map(|value| value.to_string()).unwrap_or_default(),
                    view.agent_info.map(|value| value.to_string()).unwrap_or_default(),
                    view.result,
                    view.created_at.to_rfc3339(),
                    view.request_id.unwrap_or_default(),
                ]
                .into_iter()
                .map(csv_escape)
                .collect::<Vec<_>>()
                .join(","),
            );
            csv.push('\n');
        }
        exported_rows += row_count;
        if row_count < EXPORT_BATCH_SIZE as usize {
            break;
        }
        offset += EXPORT_BATCH_SIZE;
    }
    Ok((csv, exported_rows))
}

#[allow(clippy::too_many_arguments)]
async fn write_export_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    project_id: Option<Uuid>,
    task_id: Option<Uuid>,
    action: &str,
    summary: String,
    exported_rows: usize,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), AuditError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "audit",
            action: action.to_owned(),
            project_id,
            task_id,
            target_type: "export".to_owned(),
            target_id: task_id.or(project_id),
            summary,
            diff: Some(json!({ "exported_rows": exported_rows, "format": "csv", "masked": false })),
            snapshot: None,
            output_snapshot,
            result: None,
        },
    )
    .await?;
    Ok(())
}

fn csv_escape(value: String) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

// ======================================================================
// Humanize helpers
// ======================================================================

/// risk 求值上下文的批量预取（docs/14 §5.2）：status 类别与顺序 / 成员角色 / 有工时的任务。
/// 与 enrich_logs 内联预取同一套逻辑；stats、alert_scanner 等不走 enrich 管道的场景调用本函数。
/// 后三项按需触发：页面无相关行则不查库。
pub(crate) async fn build_risk_maps(
    db: &DatabaseConnection,
    rows: &[operation_logs::Model],
) -> Result<(HashMap<Uuid, String>, HashMap<Uuid, i32>, HashMap<(Uuid, Uuid), String>, HashSet<Uuid>), sea_orm::DbErr> {
    // status ids：diff.from/to_status_id + snapshot.status_id
    let mut status_ids: BTreeSet<Uuid> = BTreeSet::new();
    for row in rows {
        if let Some(diff) = &row.diff {
            for key in ["from_status_id", "to_status_id"] {
                if let Some(id) = diff.get(key).and_then(|v| v.as_str()).and_then(|s| Uuid::parse_str(s).ok()) {
                    status_ids.insert(id);
                }
            }
        }
        if let Some(id) = row.snapshot.as_ref().and_then(|s| s.get("status_id")).and_then(|v| v.as_str()).and_then(|s| Uuid::parse_str(s).ok()) {
            status_ids.insert(id);
        }
    }
    // 一次查询同时取出 category 与 sort_order：H6/H10 用前者，H7 用后者（项目自己排的状态顺序）
    let (status_categories, status_orders): (HashMap<Uuid, String>, HashMap<Uuid, i32>) = if status_ids.is_empty() {
        (HashMap::new(), HashMap::new())
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids.into_iter().collect::<Vec<_>>()))
            .all(db)
            .await?
            .into_iter()
            .map(|s| ((s.id, s.category), (s.id, s.sort_order)))
            .unzip()
    };

    let needs_member_roles = rows.iter().any(|r| r.module == "task" && (r.action == "status_transition" || r.action == "move"));
    let member_roles: HashMap<(Uuid, Uuid), String> = if !needs_member_roles {
        HashMap::new()
    } else {
        let pids: Vec<Uuid> = rows.iter().filter_map(|r| r.project_id).collect::<BTreeSet<_>>().into_iter().collect();
        let uids: Vec<Uuid> = rows.iter().map(|r| r.actor_user_id).collect::<BTreeSet<_>>().into_iter().collect();
        project_members::Entity::find()
            .filter(project_members::Column::ProjectId.is_in(pids))
            .filter(project_members::Column::UserId.is_in(uids))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|m| ((m.project_id, m.user_id), m.role))
            .collect()
    };

    let deleted_task_ids: Vec<Uuid> = rows
        .iter()
        .filter(|r| r.module == "task" && r.action == "logical_delete")
        .filter_map(|r| r.task_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let tasks_with_worklogs: HashSet<Uuid> = if deleted_task_ids.is_empty() {
        HashSet::new()
    } else {
        work_logs::Entity::find()
            .filter(work_logs::Column::TaskId.is_in(deleted_task_ids))
            .filter(work_logs::Column::DeletedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .filter_map(|w| w.task_id)
            .collect()
    };

    Ok((status_categories, status_orders, member_roles, tasks_with_worklogs))
}

/// 批量 enrich：一次查出所有 project/task/user/status 名字, 内存拼装。
pub(crate) async fn enrich_logs(db: &DatabaseConnection, rows: Vec<operation_logs::Model>) -> Result<Vec<OperationLogView>, AuditError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }

    // 忽略的规则不给日志打 H 徽标（「忽略该规则」功能，与异常列表口径一致）
    let ignores = super::rule_ignores::load_ignores(db).await?;

    // Step 1: 一次遍历收集整页日志里出现的所有 UUID。
    // 不再按 key 分桶 —— 那等于维护一份永远追不上新字段的白名单，也正是嵌套 diff 里的
    // UUID 从来没被预取到的原因。所有引用表用同一批 id 批量查，靠「哪个表命中」判类型。
    let mut all_ids: BTreeSet<Uuid> = BTreeSet::new();
    // (project_id, field_key):自定义字段名 resolve,历史日志的字段定义可能已软删,故不按项目过滤
    let mut field_keys: BTreeSet<(Uuid, String)> = BTreeSet::new();

    for row in &rows {
        if let Some(pid) = row.project_id {
            all_ids.insert(pid);
        }
        if let Some(tid) = row.task_id {
            all_ids.insert(tid);
        }
        all_ids.insert(row.actor_user_id);
        if let Some(uid) = row.reviewed_by {
            all_ids.insert(uid);
        }
        if let Some(diff) = &row.diff {
            collect_uuids(diff, &mut all_ids);
            // custom_fields values_upserted: diff.values 的 key 是 field_key
            if let Some(pid) = row.project_id
                && let Some(obj) = diff.get("values").and_then(|v| v.as_object())
            {
                for k in obj.keys() {
                    field_keys.insert((pid, k.clone()));
                }
            }
        }
        if let Some(snap) = &row.snapshot {
            collect_uuids(snap, &mut all_ids);
        }
    }

    let id_vec: Vec<Uuid> = all_ids.into_iter().collect();
    let ids = &id_vec;

    // Step 2: 整页只查这一批 id，每张表一条 IN 查询（无逐行 N+1）
    // (项目名, 项目短键)：短键是给界面拼 `/projects/<key>` 链接的（路由只认短键，不认 uuid）
    let project_map: HashMap<Uuid, (String, String)> = if ids.is_empty() {
        HashMap::new()
    } else {
        projects::Entity::find()
            .filter(projects::Column::Id.is_in(ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|p| (p.id, (p.name, p.project_key)))
            .collect()
    };

    let task_map: HashMap<Uuid, (String, String, Uuid)> = if ids.is_empty() {
        HashMap::new()
    } else {
        tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|t| (t.id, (t.task_key, t.title, t.project_id)))
            .collect()
    };

    let user_map: HashMap<Uuid, String> = if ids.is_empty() {
        HashMap::new()
    } else {
        users::Entity::find()
            .filter(users::Column::Id.is_in(ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|u| (u.id, if !u.display_name.is_empty() { u.display_name } else { u.account }))
            .collect()
    };

    let (status_map, status_categories, status_orders): (HashMap<Uuid, String>, HashMap<Uuid, String>, HashMap<Uuid, i32>) = if ids.is_empty() {
        (HashMap::new(), HashMap::new(), HashMap::new())
    } else {
        let statuses = project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(ids.clone()))
            .all(db)
            .await?;
        (
            statuses.iter().map(|s| (s.id, s.name.clone())).collect(),
            statuses.iter().map(|s| (s.id, s.category.clone())).collect(),
            statuses.iter().map(|s| (s.id, s.sort_order)).collect(),
        )
    };

    let milestone_map: HashMap<Uuid, String> = if ids.is_empty() {
        HashMap::new()
    } else {
        milestones::Entity::find()
            .filter(milestones::Column::Id.is_in(ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|m| (m.id, m.name))
            .collect()
    };

    let period_map: HashMap<Uuid, String> = if ids.is_empty() {
        HashMap::new()
    } else {
        periods::Entity::find()
            .filter(periods::Column::Id.is_in(ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect()
    };

    let department_map: HashMap<Uuid, String> = if ids.is_empty() {
        HashMap::new()
    } else {
        departments::Entity::find()
            .filter(departments::Column::Id.is_in(ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|d| (d.id, d.name))
            .collect()
    };

    // 自定义字段名:不过滤 deleted_at —— 已删字段定义仍要服务历史日志的可读化
    let field_map: HashMap<(Uuid, String), String> = if field_keys.is_empty() {
        HashMap::new()
    } else {
        let fkeys: Vec<String> = field_keys.iter().map(|(_, k)| k.clone()).collect::<BTreeSet<_>>().into_iter().collect();
        custom_field_definitions::Entity::find()
            .filter(custom_field_definitions::Column::FieldKey.is_in(fkeys))
            .all(db)
            .await?
            .into_iter()
            .filter(|f| field_keys.contains(&(f.project_id, f.field_key.clone())))
            .map(|f| ((f.project_id, f.field_key), f.field_name))
            .collect()
    };

    // risk 求值上下文（docs/14 §5.2）：两个批量预取，均按需触发，单行求值零查询
    let needs_member_roles = rows.iter().any(|r| r.module == "task" && (r.action == "status_transition" || r.action == "move"));
    let member_roles: HashMap<(Uuid, Uuid), String> = if !needs_member_roles {
        HashMap::new()
    } else {
        let pids: Vec<Uuid> = rows.iter().filter_map(|r| r.project_id).collect::<BTreeSet<_>>().into_iter().collect();
        let uids: Vec<Uuid> = rows.iter().map(|r| r.actor_user_id).collect::<BTreeSet<_>>().into_iter().collect();
        project_members::Entity::find()
            .filter(project_members::Column::ProjectId.is_in(pids))
            .filter(project_members::Column::UserId.is_in(uids))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|m| ((m.project_id, m.user_id), m.role))
            .collect()
    };

    let deleted_task_ids: Vec<Uuid> = rows
        .iter()
        .filter(|r| r.module == "task" && r.action == "logical_delete")
        .filter_map(|r| r.task_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let tasks_with_worklogs: HashSet<Uuid> = if deleted_task_ids.is_empty() {
        HashSet::new()
    } else {
        work_logs::Entity::find()
            .filter(work_logs::Column::TaskId.is_in(deleted_task_ids))
            .filter(work_logs::Column::DeletedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .filter_map(|w| w.task_id)
            .collect()
    };

    let risk_ctx = risk::RiskContext {
        status_categories: &status_categories,
        status_orders: &status_orders,
        member_roles: &member_roles,
        tasks_with_worklogs: &tasks_with_worklogs,
    };

    // Step 3: 逐行 enrich
    let views = rows
        .into_iter()
        .map(|row| {
            // 写入时快照的人名只在本行生效：覆盖查库结果（名字以当时为准），
            // 用户后来被硬删也能读回。老日志没有快照，就走查库 → 未知。
            let mut row_users = user_map.clone();
            row_users.extend(snapshot_names(&row));
            let maps = EnrichMaps {
                status: &status_map,
                user: &row_users,
                task: &task_map,
                milestone: &milestone_map,
                period: &period_map,
                department: &department_map,
                project: &project_map,
                custom_field: &field_map,
            };
            let actor_name = resolve_actor_name(&row, &row_users);
            let reviewed_by_name = row.reviewed_by.and_then(|id| row_users.get(&id).cloned());
            let (project_name, project_key) = match row.project_id.and_then(|id| project_map.get(&id)) {
                Some((name, key)) => (Some(name.clone()), Some(key.clone())),
                None => (None, None),
            };

            let (task_key, task_title, _) = row.task_id.and_then(|id| task_map.get(&id).cloned()).unwrap_or((String::new(), String::new(), Uuid::nil()));
            let task_key_opt = if task_key.is_empty() { None } else { Some(task_key.clone()) };
            let task_title_opt = if task_title.is_empty() { None } else { Some(task_title.clone()) };

            let (from_status_name, to_status_name, assignee_name) = extract_names_from_json(&row, &status_map, &row_users);

            let diff_display = build_diff_display(&row, &maps);

            let names = SummaryNames {
                actor_name: actor_name.clone(),
                project_name: project_name.clone(),
                task_key,
                task_title,
                from_status: from_status_name.clone(),
                to_status: to_status_name.clone(),
                assignee: assignee_name.clone(),
            };
            let human_summary = build_human_summary(&row, &names, &maps);

            // 静态高风险标记（docs/14 §2）：仅借用 row，须在字段 move 前求值
            // 「忽略该规则」白名单：被忽略规则不再给日志打 H 徽标（与异常列表口径一致）
            let mut risk_flags = risk::evaluate(&row, &risk_ctx);
            risk_flags.retain(|f| !ignores.is_ignored(f.rule, row.project_id));

            OperationLogView {
                id: row.id,
                actor_user_id: row.actor_user_id,
                module: row.module,
                action: row.action,
                project_id: row.project_id,
                task_id: row.task_id,
                target_type: row.target_type,
                target_id: row.target_id,
                summary: row.summary,
                diff: row.diff,
                snapshot: row.snapshot,
                request_source: row.request_source,
                api_key_id: row.api_key_id,
                input_snapshot: row.input_snapshot,
                output_snapshot: row.output_snapshot,
                agent_info: row.agent_info,
                result: row.result,
                review_status: row.review_status,
                review_note: row.review_note,
                reviewed_by: row.reviewed_by,
                reviewed_at: row.reviewed_at,
                request_id: row.request_id,
                created_at: row.created_at,
                actor_name,
                project_name,
                project_key,
                task_key: task_key_opt,
                task_title: task_title_opt,
                from_status_name,
                to_status_name,
                assignee_name,
                reviewed_by_name,
                human_summary,
                diff_display,
                risk_flags,
            }
        })
        .collect();

    Ok(views)
}

fn extract_names_from_json(row: &operation_logs::Model, status_map: &HashMap<Uuid, String>, user_map: &HashMap<Uuid, String>) -> (Option<String>, Option<String>, Option<String>) {
    let mut from_status: Option<String> = None;
    let mut to_status: Option<String> = None;
    let mut assignee: Option<String> = None;

    if let Some(diff) = &row.diff {
        let get_status = |key: &str| -> Option<String> { diff.get(key).and_then(|v| v.as_str()).and_then(|s| Uuid::parse_str(s).ok()).and_then(|id| status_map.get(&id).cloned()) };
        from_status = get_status("from_status_id").or_else(|| get_status("from_status"));
        to_status = get_status("to_status_id").or_else(|| get_status("to_status"));
    }

    if let Some(snap) = &row.snapshot {
        assignee = snap
            .get("assignee_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .and_then(|id| user_map.get(&id).cloned());
    }

    (from_status, to_status, assignee)
}

/// 审计行的「操作人」显示名。
///
/// `user_map` 是用当前页所有 `actor_user_id` 批量查 `users` 得来的,但有两类查不到:
///   1. 引导类操作(建首个超管等)把 actor 写成 nil UUID —— 那不是「某个用户」,是系统本身;
///   2. 用户被**硬删**后,历史日志里的 `actor_user_id` 已无对应行,名字再也查不回来
///      (本仓库 `/users` 没有 DELETE 路由,实测是测试脚本直接删库造成的)。
/// 这两种以前都走 `to_string()` 兜底,于是界面上出现一串裸 UUID
/// (实测 2026-10-02: 11/577 条,其中 8 条是同一个已消失的用户,3 条是 nil UUID)。
///
/// ⚠️ 这里只能修「显示」。要让名字永久存活,得在**写日志时**把 actor 显示名快照进
///    `operation_logs`(加列 + 迁移),那属于设计变更,本次未做。
fn resolve_actor_name(row: &operation_logs::Model, user_map: &HashMap<Uuid, String>) -> String {
    if let Some(name) = user_map.get(&row.actor_user_id) {
        return name.clone();
    }
    if row.actor_user_id.is_nil() || row.request_source == "system" {
        return "系统".to_string();
    }
    "已注销用户".to_string()
}

/// build_human_summary 的已解析名称集合(集中传参,避免超长参数列表)
#[derive(Default)]
struct SummaryNames {
    actor_name: String,
    project_name: Option<String>,
    task_key: String,
    task_title: String,
    from_status: Option<String>,
    to_status: Option<String>,
    assignee: Option<String>,
}

fn build_human_summary(row: &operation_logs::Model, names: &SummaryNames, maps: &EnrichMaps<'_>) -> String {
    let agent_prefix = if row.request_source == "mcp" || row.request_source == "openapi" {
        row.agent_info
            .as_ref()
            .and_then(|j| j.get("name"))
            .and_then(|v| v.as_str())
            // 不带尾空格:尾部拼接处统一补一个空格,避免双空格。
            // 2026-11-08:不再拼「🤖 」emoji 前缀 —— 与站内线性图标语言不符;
            // 存量行里的旧前缀由前端展示层(action-labels::humanizeSummary)剥掉。
            .map(|n| n.to_string())
            .unwrap_or_else(|| "Agent".to_string())
    } else {
        String::new()
    };

    // wiki 文档标题: 优先 snapshot.wiki_title (fan-out 行), 兜底 diff.wiki_title (delete)
    let wiki_title = row
        .snapshot
        .as_ref()
        .and_then(|s| s.get("wiki_title"))
        .and_then(|v| v.as_str())
        .or_else(|| row.diff.as_ref().and_then(|d| d.get("wiki_title")).and_then(|v| v.as_str()));

    let target = match row.target_type.as_str() {
        "task" => {
            let key = if !names.task_key.is_empty() { &names.task_key } else { "task" };
            let title = if !names.task_title.is_empty() { format!(" \"{}\"", names.task_title) } else { String::new() };
            format!("{}{}", key, title)
        }
        "project" => names.project_name.clone().unwrap_or_else(|| "project".to_string()),
        "wiki" => wiki_title.map(|t| format!("《{}》", t)).unwrap_or_else(|| "文档".to_string()),
        _ => row.target_type.clone(),
    };

    // save 的版本跨度 (docs/15 §5.3): "（v12 → v15）"
    let wiki_save_span = if row.module == "wiki" && row.action == "save" {
        row.diff.as_ref().and_then(|d| {
            let from = d.get("from_version")?.as_i64()?;
            let to = d.get("to_version")?.as_i64()?;
            Some((from, to))
        })
    } else {
        None
    };

    // 命中有专门模板 → Some(动作描述);否则 None,兜底用写入点的人话 summary
    let action_desc: Option<String> = match (row.module.as_str(), row.action.as_str(), &names.from_status, &names.to_status) {
        ("task", "status_transition", Some(f), Some(t)) => Some(format!("把状态从「{}」改为「{}」", f, t)),
        ("task", "create", _, _) => Some("创建了任务".to_string()),
        ("task", "update", _, _) => Some("更新了任务".to_string()),
        ("task", "assign", _, _) => Some(names.assignee.as_ref().map(|a| format!("分配给 {}", a)).unwrap_or_else(|| "分配了负责人".to_string())),
        ("task", "move", _, _) => {
            let resolve_parent = |key: &str| -> Option<String> {
                let s = row.diff.as_ref()?.get(key)?.as_str()?;
                if s.is_empty() {
                    return Some("顶层".to_string());
                }
                let id = Uuid::parse_str(s).ok()?;
                maps.task.get(&id).map(|(k, t, _)| if t.is_empty() { k.clone() } else { format!("{} \"{}\"", k, t) })
            };
            let from = resolve_parent("from_parent_id").or_else(|| resolve_parent("parent_task_id"));
            let to = resolve_parent("to_parent_id").or_else(|| resolve_parent("parent_task_id"));
            match (from, to) {
                (Some(f), Some(t)) => Some(format!("把任务从「{}」移动到「{}」", f, t)),
                _ => Some("移动了任务".to_string()),
            }
        }
        ("custom_fields", "values_upserted", _, _) => {
            let names: Vec<String> = row
                .diff
                .as_ref()
                .and_then(|d| d.get("values"))
                .and_then(|v| v.as_object())
                .map(|obj| {
                    obj.keys()
                        .map(|k| row.project_id.and_then(|pid| maps.custom_field.get(&(pid, k.clone())).cloned()).unwrap_or_else(|| k.clone()))
                        .collect()
                })
                .unwrap_or_default();
            if names.is_empty() {
                Some("更新了自定义字段".to_string())
            } else {
                Some(format!("更新了自定义字段（{}）", names.join("、")))
            }
        }
        ("project", "create", _, _) => Some("创建了项目".to_string()),
        ("wiki", "create", _, _) => Some("创建了文档".to_string()),
        ("wiki", "update", _, _) => Some("更新了文档".to_string()),
        ("wiki", "save", _, _) => Some(
            wiki_save_span
                .map(|(from, to)| format!("修改了文档内容（v{} → v{}）", from, to))
                .unwrap_or_else(|| "保存了文档".to_string()),
        ),
        ("wiki", "delete", _, _) => Some("删除了文档".to_string()),
        ("wiki", "link", _, _) => Some("关联了文档".to_string()),
        ("wiki", "unlink", _, _) => Some("解挂了文档".to_string()),
        _ => None,
    };

    // 2026-11-08:「👤 」emoji 前缀一并去掉(和上面「🤖 」同批)—— 摘要是纯文本,
    // emoji 头像和站内 24 网格线性图标是两套语言;是谁操作的,列表/详情各有独立列与徽章。
    let who = if !agent_prefix.is_empty() { agent_prefix } else { names.actor_name.clone() };
    match action_desc {
        Some(desc) => format!("{} {} {}", who, desc, target),
        // 兜底:写入点的 summary 均为中文人话(如「应用矩阵策略,重建 N 条流转规则」),不再裸拼 module/action
        None => format!("{} {}", who, row.summary),
    }
}

/// 收集任意深度 JSON 里的 UUID。
///
/// ⚠️ 用**显式栈**而不是递归：`diff` 一般只有几十个节点，递归当然也能跑，但显式栈让
///    成本一目了然 —— 每个 JSON 节点恰好访问一次、O(n)，没有调用栈开销，也没有深层
///    嵌套把栈压爆的可能。只走 value，不走 object 的 key（写入时快照的 `_names`
///    用 UUID 当 key，那些是名字索引，不是要查库的引用）。
pub(crate) fn collect_uuids(value: &Value, out: &mut BTreeSet<Uuid>) {
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        match v {
            Value::String(s) => {
                if let Ok(id) = Uuid::parse_str(s) {
                    out.insert(id);
                }
            }
            Value::Array(items) => stack.extend(items.iter()),
            Value::Object(map) => stack.extend(map.values()),
            _ => {}
        }
    }
}

/// 写入时快照的人名表：`diff._names` 用 UUID 当 key，用户被硬删后仍能读回名字。
/// 老日志没有这个字段，返回空表（不做兼容兜底，按新口径显示「未知」）。
fn snapshot_names(row: &operation_logs::Model) -> HashMap<Uuid, String> {
    let Some(names) = row
        .diff
        .as_ref()
        .and_then(|d| d.get("_names"))
        .and_then(|v| v.as_object())
    else {
        return HashMap::new();
    };
    names
        .iter()
        .filter_map(|(k, v)| Some((Uuid::parse_str(k).ok()?, v.as_str()?.to_owned())))
        .collect()
}

/// enrich 阶段批量预取的名称解析表:diff_display / human_summary 共用,逐行零查询。
struct EnrichMaps<'a> {
    status: &'a HashMap<Uuid, String>,
    user: &'a HashMap<Uuid, String>,
    task: &'a HashMap<Uuid, (String, String, Uuid)>,
    milestone: &'a HashMap<Uuid, String>,
    period: &'a HashMap<Uuid, String>,
    department: &'a HashMap<Uuid, String>,
    /// 项目 id → (名称, 短键);webhook 订阅等 diff 里的 project_ids 用
    project: &'a HashMap<Uuid, (String, String)>,
    /// (project_id, field_key) → field_name;含已软删定义(历史日志仍要可读)
    custom_field: &'a HashMap<(Uuid, String), String>,
}

/// diff 里有姊妹可读字段(如 grantee_name)或纯内部引用、不值得展示的 key
const SKIP_KEYS: &[&str] = &["grantee_id", "template_id", "project_id", "changed", "_names"];

/// diff key → 中文标签。未收录的 key 原样展示(如 priority)。
pub(super) fn field_label(key: &str) -> &str {
    match key {
        "title" => "标题",
        "description" => "描述",
        // 这两个以前直接漏给界面（addLabel / depends_on_task_key），门阀卡和动态卡里
        // 都是一串工程字段名（2026-11-24 用户截图）。
        "addLabel" | "add_label" | "labels" => "标签",
        "depends_on_task_key" | "depends_on" => "前置任务",
        "assignee_id" => "负责人",
        "reviewer_id" => "评审人",
        "from_status_id" | "from_status" => "原状态",
        "to_status_id" | "to_status" => "目标状态",
        "status_id" => "状态",
        "parent_task_id" => "父任务",
        "task_id" => "任务",
        "milestone_id" => "里程碑",
        "period_id" => "周期",
        "target_period_id" => "目标周期",
        "period_ids" => "周期",
        "priority" => "优先级",
        "resolution" => "关闭结论",
        "estimate" => "预估",
        "estimate_minutes" => "预估(分钟)",
        "due_date" => "截止日期",
        "start_at" => "开始日期",
        "due_at" => "截止日期",
        "estimated_hours" => "预估工时",
        "user_id" => "用户",
        "manager_user_id" => "负责人",
        "archived_by" => "归档人",
        "deleted_by" => "删除人",
        "department_id" => "部门",
        "primary_department_id" => "主责部门",
        "parent_id" => "上级",
        "name" => "名称",
        "role" => "角色",
        "task_key" => "任务编号",
        "mime_type" => "类型",
        "byte_size" => "大小(字节)",
        "from_version" => "起始版本",
        "to_version" => "目标版本",
        "inserted_count" => "重建规则数",
        "require_approval_on_done_back" => "完成回退需审批",
        "require_handover_on_review" => "评审需交接单",
        "allow_incomplete_subtasks" => "允许子任务未完成进评审",
        "hours" => "工时(小时)",
        "work_date" => "工时日期",
        "deleted_at" => "删除时间",
        // —— 流转规则(transition_rules)五维,历史 rule_create/update/delete 事件的 diff ——
        "action" => "动作",
        "from_category" => "原状态分类",
        "to_category" => "目标状态分类",
        "project_role" => "项目角色",
        "task_relation" => "任务关系",
        // —— 彻底删除(purge)回执 ——
        "dry_run" => "演习模式",
        "tables" => "删除明细",
        "subtask_count" => "子任务数",
        // —— Webhook 订阅 ——
        "channel_type" => "渠道",
        "events" => "订阅事件",
        "project_ids" => "项目",
        "secret" => "密钥",
        "is_active" => "启用状态",
        // —— 状态/里程碑/周期 ——
        "status_ids" => "关联状态",
        "category" => "状态分类",
        "start_date" => "开始日期",
        "end_date" => "结束日期",
        "deferred" => "顺延任务数",
        // —— Wiki / 授权 ——
        "bytes" => "字节数",
        "grantee_type" => "授权对象类型",
        "grantee_name" => "授权对象",
        "wiki_title" => "文档标题",
        "format" => "格式",
        // —— 账号 / API 密钥 / 用户 / 附件 ——
        "key_prefix" => "密钥前缀",
        "account" => "账号",
        "system_role" => "系统角色",
        "display_name" => "显示名",
        "email" => "邮箱",
        "password" => "密码",
        "departments" => "所属部门",
        "file_name" => "文件名",
        // —— 邮件设置 ——
        "enabled" => "启用",
        "host" => "SMTP 服务器",
        "email_notify_enabled" => "邮件通知",
        // —— 审计导出 / 忽略规则 / 评论 / 模板 / 工时 ——
        "exported_rows" => "导出行数",
        "masked" => "已脱敏",
        "rule" => "规则",
        "reason" => "原因",
        "body" => "内容",
        "template_name" => "模板",
        "project_key" => "项目标识",
        "auto" => "自动登记",
        other => other,
    }
}

/// 各模块枚举值 → 中文(仅在对应 key 下生效,避免误翻普通文本)。
/// 口径与项目成员页/规则编辑器一致:manager→负责人、todo→待办 等。
fn rule_enum_text(key: &str, value: &str) -> Option<&'static str> {
    let text = match key {
        "action" => match value {
            "allow" => "允许",
            "block" => "禁止",
            "require_handover" => "需交接单",
            "allow_incomplete_subtasks" => "允许子任务未完成",
            _ => return None,
        },
        "from_category" | "to_category" | "category" => match value {
            "todo" => "待办",
            "active" => "进行中",
            "review" => "评审中",
            "done" => "已完成",
            _ => return None,
        },
        "project_role" => match value {
            "manager" => "负责人",
            "member" => "成员",
            "viewer" => "观察者",
            _ => return None,
        },
        "task_relation" => match value {
            "assignee" => "负责人",
            "reviewer" => "评审人",
            "reporter" => "创建人",
            _ => return None,
        },
        // —— bug 关闭结论(与 tasks/service.rs 的 RESOLUTION_* 常量、前端 RESOLUTION_OPTIONS 对齐) ——
        "resolution" => match value {
            "fixed" => "已修复",
            "deferred" => "暂缓",
            "wontfix" => "不予修复",
            "duplicate" => "重复",
            "unreproducible" => "无法复现",
            _ => return None,
        },
        // —— Webhook 渠道/事件/密钥操作(与 webhooks/service.rs 的 CHANNEL_TYPES、ALLOWED_EVENTS 对齐) ——
        "channel_type" => match value {
            "generic" => "通用",
            "feishu" => "飞书",
            "wecom" => "企业微信",
            "dingtalk" => "钉钉",
            _ => return None,
        },
        "events" => match value {
            "task.created" => "任务创建",
            "task.status_changed" => "任务状态变更",
            "task.commented" => "任务评论",
            "task.assigned" => "任务指派",
            "task.review_requested" => "任务评审请求",
            "task.mentioned" => "任务提及",
            "task.deleted" => "任务删除",
            "task.unblocked" => "任务解除阻塞",
            "task.reblocked" => "任务恢复阻塞",
            "task.parent_ready" => "父任务就绪",
            "alert.raised" => "告警触发",
            _ => return None,
        },
        "secret" => match value {
            "cleared" => "已清除",
            "rotated" => "已轮换",
            _ => return None,
        },
        // —— Wiki 页面格式 / 审计导出格式 ——
        "format" => match value {
            "html" => "HTML",
            "md" => "Markdown",
            "csv" => "CSV",
            _ => return None,
        },
        "grantee_type" => match value {
            "user" => "用户",
            "department" => "部门",
            _ => return None,
        },
        "system_role" => match value {
            "super_admin" => "超级管理员",
            "user" => "普通用户",
            _ => return None,
        },
        _ => return None,
    };
    Some(text)
}

/// 标量值 → 可读文本:ID 查名、null→未设置、bool→是/否、时间串→本地格式;查不到的 ID 降级「已删除 (前8位)」。
fn scalar_text(v: &Value, key: &str, maps: &EnrichMaps<'_>) -> String {
    match v {
        Value::Null => "未设置".to_string(),
        Value::Bool(b) => if *b { "是" } else { "否" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if let Ok(id) = Uuid::parse_str(s) {
                // 按 UUID 归属解析，不再按 key 白名单：新字段 / 工具写出的别名不需要改这里，
                // 嵌套 diff 里的 UUID 也在 collect_uuids 那一层一视同仁地预取了。
                if id.is_nil() {
                    return "系统".to_string();
                }
                if let Some(name) = maps.user.get(&id) {
                    return name.clone();
                }
                if let Some(name) = maps.status.get(&id) {
                    return name.clone();
                }
                if let Some((k, t, _)) = maps.task.get(&id) {
                    return if t.is_empty() { k.clone() } else { format!("{} \"{}\"", k, t) };
                }
                if let Some(name) = maps.milestone.get(&id) {
                    return name.clone();
                }
                if let Some(name) = maps.period.get(&id) {
                    return name.clone();
                }
                if let Some(name) = maps.department.get(&id) {
                    return name.clone();
                }
                if let Some((name, key)) = maps.project.get(&id) {
                    return format!("{} ({})", name, key);
                }
                // P1：查不到就是查不到，不武断说「已删除」—— 多半只是这条日志写入时
                // 没有快照、或引用对象后来被清掉了。
                return format!("未知引用 ({})", &id.to_string()[..8]);
            }
            // ISO 时间串 → 紧凑格式(不转换时区,保持与服务端一致的 UTC 视角)
            if let Ok(ts) = DateTime::parse_from_rfc3339(s) {
                return ts.format("%Y-%m-%d %H:%M").to_string();
            }
            // 流转规则枚举值中文化(按 key 分发,避免误翻普通文本)
            if let Some(text) = rule_enum_text(key, s) {
                return text.to_string();
            }
            s.clone()
        }
        // purge 回执的 tables([{table,count,cascade}]):只列实际删了行的表,格式「表名(行数)」;
        // 全量明细(含 0 行表)留在「高级详情」原始 JSON
        Value::Array(arr) if key == "tables" => {
            let deleted: Vec<String> = arr
                .iter()
                .filter_map(|item| {
                    let obj = item.as_object()?;
                    let name = obj.get("table")?.as_str()?;
                    let count = obj.get("count")?.as_i64()?;
                    (count > 0).then(|| format!("{}({})", name, count))
                })
                .collect();
            if deleted.is_empty() { "各表 0 行".to_string() } else { deleted.join("、") }
        }
        // 数组(如 period_ids):逐元素 resolve 后顿号拼接
        Value::Array(arr) => arr.iter().map(|item| scalar_text(item, key, maps)).collect::<Vec<_>>().join("、"),
        // 嵌套对象不在这里展示,留在「高级详情」看原始 JSON
        Value::Object(_) => String::new(),
    }
}

/// 把 diff JSON 摊平成「中文标签 + 已 resolve 的值」列表,前端直接渲染。
/// 特殊形态:{before, after} → 「x → y」;values{field_key} → 字段名逐条;嵌套大对象跳过。
fn build_diff_display(row: &operation_logs::Model, maps: &EnrichMaps<'_>) -> Vec<DiffDisplayItem> {
    let Some(diff) = row.diff.as_ref().and_then(|d| d.as_object()) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    // {before, after} 对比形态(work_log_updated 等):对象则逐字段「x → y」,标量则整条合成
    if let (Some(before), Some(after)) = (diff.get("before"), diff.get("after")) {
        match (before.as_object(), after.as_object()) {
            (Some(bo), Some(ao)) => {
                let keys: BTreeSet<&String> = bo.keys().chain(ao.keys()).collect();
                for k in keys {
                    let bv = bo.get(k).unwrap_or(&Value::Null);
                    let av = ao.get(k).unwrap_or(&Value::Null);
                    if bv == av {
                        continue;
                    }
                    let btxt = scalar_text(bv, k, maps);
                    let atxt = scalar_text(av, k, maps);
                    if btxt.is_empty() || atxt.is_empty() {
                        continue;
                    }
                    items.push(DiffDisplayItem {
                        label: field_label(k).to_string(),
                        value: format!("{} → {}", btxt, atxt),
                    });
                }
            }
            _ => {
                let btxt = scalar_text(before, "before", maps);
                let atxt = scalar_text(after, "after", maps);
                items.push(DiffDisplayItem {
                    label: "内容".to_string(),
                    value: format!("{} → {}", btxt, atxt),
                });
            }
        }
    }
    for (key, value) in diff {
        if SKIP_KEYS.contains(&key.as_str()) {
            continue;
        }
        if key == "before" || key == "after" {
            continue; // 已在上面处理
        }
        // custom_fields values_upserted: values 对象的 key 是 field_key,逐条摊平成字段名
        if key == "values" {
            if let Some(obj) = value.as_object() {
                for (fk, fv) in obj {
                    let fname = row.project_id.and_then(|pid| maps.custom_field.get(&(pid, fk.clone())).cloned()).unwrap_or_else(|| fk.clone());
                    items.push(DiffDisplayItem {
                        label: fname,
                        value: scalar_text(fv, key, maps),
                    });
                }
            }
            continue;
        }
        // 逐字段 {before, after} 形态(work_log_updated 等:「hours: {before: 2, after: 3}」)
        if let Some(obj) = value.as_object() {
            if obj.contains_key("before") || obj.contains_key("after") {
                let btxt = scalar_text(obj.get("before").unwrap_or(&Value::Null), key, maps);
                let atxt = scalar_text(obj.get("after").unwrap_or(&Value::Null), key, maps);
                if btxt.is_empty() && atxt.is_empty() {
                    continue;
                }
                items.push(DiffDisplayItem {
                    label: field_label(key).to_string(),
                    value: format!("{} → {}", btxt, atxt),
                });
            }
            // 其他嵌套对象(规则矩阵等)跳过,留在「高级详情」
            continue;
        }
        let text = scalar_text(value, key, maps);
        if text.is_empty() {
            continue;
        }
        items.push(DiffDisplayItem {
            label: field_label(key).to_string(),
            value: text,
        });
    }
    items
}

// ---------- L1 变更回执 ----------

/// 回执单侧值的最大长度:标题/描述可能很长,回执只是给 Agent 转告发起人的摘要,
/// 完整新旧值仍在审计日志的 input/output snapshot 里。
const RECEIPT_VALUE_CLIP: usize = 80;

fn clip_receipt_text(text: &str) -> String {
    if text.chars().count() > RECEIPT_VALUE_CLIP {
        let clipped: String = text.chars().take(RECEIPT_VALUE_CLIP).collect();
        format!("{clipped}…")
    } else {
        text.to_string()
    }
}

/// 数组按集合语义归一(排序):period_ids 等字段顺序无关,乱序不算变更。
/// 仅用于比较;展示仍用原始顺序,忠实反映调用方传入的内容。
fn normalize_set(v: &Value) -> Value {
    match v {
        Value::Array(arr) => {
            let mut items = arr.clone();
            items.sort_by_key(|item| item.to_string());
            Value::Array(items)
        }
        _ => v.clone(),
    }
}

/// 把一次任务 update 的 diff(新值)与 old(改前任务快照)合成「字段: 旧值 → 新值」可读列表。
/// 纯函数,maps 由 build_change_receipt 预取;no-op 写入(新旧 resolve 文本相同)不进回执。
fn compose_change_receipt(diff: &serde_json::Map<String, Value>, old: &Value, maps: &EnrichMaps<'_>) -> Vec<DiffDisplayItem> {
    let mut items = Vec::new();
    for (key, new_v) in diff {
        if SKIP_KEYS.contains(&key.as_str()) {
            continue;
        }
        let old_v = old.get(key).cloned().unwrap_or(Value::Null);
        if &old_v == new_v {
            continue;
        }
        // 集合字段(period_ids)乱序等价:归一后再比
        if normalize_set(&old_v) == normalize_set(new_v) {
            continue;
        }
        let before = scalar_text(&old_v, key, maps);
        let after = scalar_text(new_v, key, maps);
        // 「resolve 后文本等价」的场景也不算变更
        if before == after {
            continue;
        }
        items.push(DiffDisplayItem {
            label: field_label(key).to_string(),
            value: format!("{} → {}", clip_receipt_text(&before), clip_receipt_text(&after)),
        });
    }
    items
}

/// L1 变更回执:为 MCP/OpenAPI 来源的任务 update 生成可读的「旧值 → 新值」明细,
/// Agent 拿到后原样转告发起人(变更快照二次确认);web 端不生成,人在界面上直接看结果。
/// 名称 resolve 与审计 enrich 共用同一套 humanize 规则(scalar_text/field_label)。
pub async fn build_change_receipt(db: &DatabaseConnection, diff: &serde_json::Map<String, Value>, old: &Value) -> Result<Vec<DiffDisplayItem>, sea_orm::DbErr> {
    if diff.is_empty() {
        return Ok(Vec::new());
    }
    // 新值(diff)与旧值(old)里出现的 UUID 都要 resolve 成人名/名称
    let mut user_ids = BTreeSet::new();
    let mut task_ids = BTreeSet::new();
    let mut status_ids = BTreeSet::new();
    let mut milestone_ids = BTreeSet::new();
    let mut period_ids = BTreeSet::new();
    for (key, new_v) in diff {
        let old_v = old.get(key);
        let collect = |set: &mut BTreeSet<Uuid>| {
            for v in [Some(new_v), old_v].into_iter().flatten() {
                match v {
                    Value::String(s) => {
                        if let Ok(id) = Uuid::parse_str(s) {
                            set.insert(id);
                        }
                    }
                    Value::Array(arr) => {
                        for item in arr {
                            if let Some(Ok(id)) = item.as_str().map(Uuid::parse_str) {
                                set.insert(id);
                            }
                        }
                    }
                    _ => {}
                }
            }
        };
        match key.as_str() {
            "assignee_id" | "reviewer_id" => collect(&mut user_ids),
            "parent_task_id" => collect(&mut task_ids),
            "status_id" => collect(&mut status_ids),
            "milestone_id" => collect(&mut milestone_ids),
            "period_ids" => collect(&mut period_ids),
            _ => {}
        }
    }

    let user_map: HashMap<Uuid, String> = if user_ids.is_empty() {
        HashMap::new()
    } else {
        users::Entity::find()
            .filter(users::Column::Id.is_in(user_ids.into_iter().collect::<Vec<_>>()))
            .all(db)
            .await?
            .into_iter()
            .map(|u| (u.id, if !u.display_name.is_empty() { u.display_name } else { u.account }))
            .collect()
    };
    let task_map: HashMap<Uuid, (String, String, Uuid)> = if task_ids.is_empty() {
        HashMap::new()
    } else {
        tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(task_ids.into_iter().collect::<Vec<_>>()))
            .all(db)
            .await?
            .into_iter()
            .map(|t| (t.id, (t.task_key, t.title, t.project_id)))
            .collect()
    };
    let status_map: HashMap<Uuid, String> = if status_ids.is_empty() {
        HashMap::new()
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids.into_iter().collect::<Vec<_>>()))
            .all(db)
            .await?
            .into_iter()
            .map(|s| (s.id, s.name))
            .collect()
    };
    let milestone_map: HashMap<Uuid, String> = if milestone_ids.is_empty() {
        HashMap::new()
    } else {
        milestones::Entity::find()
            .filter(milestones::Column::Id.is_in(milestone_ids.into_iter().collect::<Vec<_>>()))
            .all(db)
            .await?
            .into_iter()
            .map(|m| (m.id, m.name))
            .collect()
    };
    let period_map: HashMap<Uuid, String> = if period_ids.is_empty() {
        HashMap::new()
    } else {
        periods::Entity::find()
            .filter(periods::Column::Id.is_in(period_ids.into_iter().collect::<Vec<_>>()))
            .all(db)
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect()
    };
    let department_map: HashMap<Uuid, String> = HashMap::new();
    let project_map: HashMap<Uuid, (String, String)> = HashMap::new();
    let field_map: HashMap<(Uuid, String), String> = HashMap::new();
    let maps = EnrichMaps {
        status: &status_map,
        user: &user_map,
        task: &task_map,
        milestone: &milestone_map,
        period: &period_map,
        department: &department_map,
        project: &project_map,
        custom_field: &field_map,
    };
    Ok(compose_change_receipt(diff, old, &maps))
}

impl From<operation_logs::Model> for OperationLogView {
    fn from(value: operation_logs::Model) -> Self {
        // 不查库：以空上下文求值，仅 module×action 无上下文依赖的规则会命中
        let empty_cats = HashMap::new();
        let empty_orders = HashMap::new();
        let empty_roles = HashMap::new();
        let empty_wl = HashSet::new();
        let risk_ctx = risk::RiskContext {
            status_categories: &empty_cats,
            status_orders: &empty_orders,
            member_roles: &empty_roles,
            tasks_with_worklogs: &empty_wl,
        };
        let risk_flags = risk::evaluate(&value, &risk_ctx);
        Self {
            id: value.id,
            actor_user_id: value.actor_user_id,
            module: value.module,
            action: value.action,
            project_id: value.project_id,
            task_id: value.task_id,
            target_type: value.target_type,
            target_id: value.target_id,
            summary: value.summary,
            diff: value.diff,
            snapshot: value.snapshot,
            request_source: value.request_source,
            api_key_id: value.api_key_id,
            input_snapshot: value.input_snapshot,
            output_snapshot: value.output_snapshot,
            agent_info: value.agent_info,
            result: value.result,
            review_status: value.review_status,
            review_note: value.review_note,
            reviewed_by: value.reviewed_by,
            reviewed_at: value.reviewed_at,
            request_id: value.request_id,
            created_at: value.created_at,
            // From<Model> 不查库, humanize 字段留空; list 接口统一走 enrich_logs
            actor_name: String::new(),
            project_name: None,
            project_key: None,
            task_key: None,
            task_title: None,
            from_status_name: None,
            to_status_name: None,
            assignee_name: None,
            reviewed_by_name: None,
            human_summary: String::new(),
            diff_display: Vec::new(),
            risk_flags,
        }
    }
}

// ---------- 人工纠偏 ----------

const VALID_REVIEW_STATUSES: &[&str] = &["none", "flagged", "acknowledged", "reviewed", "corrected", "disputed"];

pub async fn review_log(db: &DatabaseConnection, current_user: &CurrentUser, log_id: Uuid, review_status: &str, review_note: Option<String>) -> Result<(), AuditError> {
    if !VALID_REVIEW_STATUSES.contains(&review_status) {
        return Err(AuditError::PreconditionFailed(format!("review_status 必须是 none/reviewed/corrected 之一, 当前={review_status}")));
    }

    let log = operation_logs::Entity::find_by_id(log_id).one(db).await?.ok_or(AuditError::NotFound)?;

    can_review_log(db, current_user, &log).await?;

    let now = Utc::now();
    let mut am: operation_logs::ActiveModel = log.into();
    am.review_status = Set(review_status.to_owned());
    am.review_note = Set(review_note);
    am.reviewed_by = Set(Some(current_user.user_id));
    am.reviewed_at = Set(Some(now));
    am.update(db).await?;
    Ok(())
}

pub async fn revert_log(db: &DatabaseConnection, current_user: &CurrentUser, log_id: Uuid, note: Option<String>) -> Result<TaskView, AuditError> {
    let log = operation_logs::Entity::find_by_id(log_id).one(db).await?.ok_or(AuditError::NotFound)?;

    can_review_log(db, current_user, &log).await?;

    // 前置条件检查
    if log.request_source == "web" {
        return Err(AuditError::PreconditionFailed("web 端产生的日志不支持纠偏, 仅 Agent/OpenAPI 操作可回滚".to_owned()));
    }
    if log.target_type != "task" {
        return Err(AuditError::PreconditionFailed(format!("暂不支持 target_type={} 的纠偏, 仅 task 操作可回滚", log.target_type)));
    }
    let task_id = log.task_id.ok_or_else(|| AuditError::PreconditionFailed("日志缺少 task_id".to_owned()))?;

    // 关键安全检查: task 最新的一条 operation_log 必须就是当前 log
    let latest_log = operation_logs::Entity::find()
        .filter(operation_logs::Column::TaskId.eq(task_id))
        .order_by_desc(operation_logs::Column::CreatedAt)
        .order_by_desc(operation_logs::Column::Id)
        .one(db)
        .await?;
    match latest_log {
        Some(l) if l.id == log.id => {}
        Some(_) => {
            return Err(AuditError::PreconditionFailed("该 task 在本次操作后又被修改过, 不能安全纠偏".to_owned()));
        }
        None => {
            return Err(AuditError::PreconditionFailed("找不到 task 对应的 operation_log".to_owned()));
        }
    }

    // 从 snapshot(操作前快照) 取原 status_id
    let original_status_id = extract_status_id_from_snapshot(&log)?;

    // 查出 task_key (transition 需要 task_key)
    let task = tasks::Entity::find_by_id(task_id).one(db).await?.ok_or(AuditError::NotFound)?;

    // 执行纠偏: 把 task 转回操作前状态 (transition 会自动产生 web 来源的 operation_log)
    let request = TransitionTaskRequest {
        status_id: original_status_id,
        actual_hours: None,
        work_log_note: None,
        resolution: None,
        // 纠偏前已确认「本 log 就是该 task 最新一条」，故以当前版本为锁条件：
        // 若查询与 transition 之间又有人改动，会 409 拒绝而非静默覆盖。
        expected_updated_at: Some(task.updated_at),
    };
    let task_view = service::transition(db, current_user, &task.task_key, request)
        .await
        .map_err(|e| AuditError::PreconditionFailed(format!("transition 执行失败: {e}")))?;

    // 标记原 log 为 corrected
    let now = Utc::now();
    let mut am: operation_logs::ActiveModel = log.into();
    am.review_status = Set("corrected".to_owned());
    // 优先用人工填的撤回原因;没填则留默认句,保证审计痕迹可读。
    let note = note.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "reverted by human".to_owned());
    am.review_note = Set(Some(note));
    am.reviewed_by = Set(Some(current_user.user_id));
    am.reviewed_at = Set(Some(now));
    am.update(db).await?;

    Ok(task_view)
}

fn extract_status_id_from_snapshot(log: &operation_logs::Model) -> Result<Uuid, AuditError> {
    let snapshot = log.snapshot.as_ref().ok_or_else(|| AuditError::PreconditionFailed("日志缺少 snapshot 字段, 无法还原".to_owned()))?;
    let status_id_val = snapshot.get("status_id").ok_or_else(|| AuditError::PreconditionFailed("snapshot 中没有 status_id".to_owned()))?;
    let status_id_str = status_id_val.as_str().ok_or_else(|| AuditError::PreconditionFailed("snapshot.status_id 不是字符串".to_owned()))?;
    Uuid::parse_str(status_id_str).map_err(|e| AuditError::PreconditionFailed(format!("snapshot.status_id 不是合法 UUID: {e}")))
}

async fn can_review_log(db: &DatabaseConnection, current_user: &CurrentUser, log: &operation_logs::Model) -> Result<(), AuditError> {
    if current_user.system_role.is_super_admin() {
        return Ok(());
    }
    if let Some(pid) = log.project_id {
        let is_manager = project_members::Entity::find()
            .filter(project_members::Column::ProjectId.eq(pid))
            .filter(project_members::Column::UserId.eq(current_user.user_id))
            .filter(project_members::Column::Role.eq("manager"))
            .filter(project_members::Column::RevokedAt.is_null())
            .count(db)
            .await?
            > 0;
        if is_manager {
            return Ok(());
        }
    }
    Err(AuditError::Forbidden)
}

// ======================================================================
// Tests:可读性收口的纯函数(human_summary / diff_display / scalar_text 等)
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 最小可用的日志行:默认值 + 指定 module/action,各测试按需覆写 diff/snapshot 等字段
    fn row(module: &str, action: &str) -> operation_logs::Model {
        operation_logs::Model {
            id: Uuid::new_v4(),
            actor_user_id: Uuid::new_v4(),
            module: module.to_string(),
            action: action.to_string(),
            project_id: None,
            task_id: None,
            target_type: "task".to_string(),
            target_id: None,
            summary: String::new(),
            diff: None,
            snapshot: None,
            request_source: "web".to_string(),
            api_key_id: None,
            input_snapshot: None,
            output_snapshot: None,
            agent_info: None,
            result: "success".to_string(),
            review_status: "none".to_string(),
            review_note: None,
            reviewed_by: None,
            reviewed_at: None,
            request_id: None,
            commit_hash: None,
            created_at: Utc::now(),
        }
    }

    /// EnrichMaps 的 owned 版本:测试里改完 HashMap 再 borrow() 出借用视图
    #[derive(Default)]
    struct TestMaps {
        status: HashMap<Uuid, String>,
        user: HashMap<Uuid, String>,
        task: HashMap<Uuid, (String, String, Uuid)>,
        milestone: HashMap<Uuid, String>,
        period: HashMap<Uuid, String>,
        department: HashMap<Uuid, String>,
        project: HashMap<Uuid, (String, String)>,
        custom_field: HashMap<(Uuid, String), String>,
    }

    impl TestMaps {
        fn borrow(&self) -> EnrichMaps<'_> {
            EnrichMaps {
                status: &self.status,
                user: &self.user,
                task: &self.task,
                milestone: &self.milestone,
                period: &self.period,
                department: &self.department,
                project: &self.project,
                custom_field: &self.custom_field,
            }
        }
    }

    /// 任务上下文的 human_summary 快捷调用(actor=Admin, 任务 PKV-1 "示例任务")
    fn human_summary(row: &operation_logs::Model, maps: &EnrichMaps<'_>, from: &Option<String>, to: &Option<String>, assignee: &Option<String>) -> String {
        let names = SummaryNames {
            actor_name: "Admin".to_string(),
            task_key: "PKV-1".to_string(),
            task_title: "示例任务".to_string(),
            from_status: from.clone(),
            to_status: to.clone(),
            assignee: assignee.clone(),
            ..Default::default()
        };
        build_human_summary(row, &names, maps)
    }

    /// 无序比较:diff JSON 的 key 顺序不应影响断言
    fn as_pairs(items: &[DiffDisplayItem]) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = items.iter().map(|i| (i.label.clone(), i.value.clone())).collect();
        v.sort();
        v
    }

    fn sorted(mut v: Vec<(&str, &str)>) -> Vec<(String, String)> {
        v.sort();
        v.into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    // ---------- field_label ----------

    #[test]
    fn field_label_maps_known_keys_and_passes_through_unknown() {
        assert_eq!(field_label("title"), "标题");
        assert_eq!(field_label("from_status_id"), "原状态");
        assert_eq!(field_label("to_status"), "目标状态");
        assert_eq!(field_label("hours"), "工时(小时)");
        assert_eq!(field_label("action"), "动作");
        assert_eq!(field_label("from_category"), "原状态分类");
        assert_eq!(field_label("to_category"), "目标状态分类");
        assert_eq!(field_label("project_role"), "项目角色");
        assert_eq!(field_label("task_relation"), "任务关系");
        assert_eq!(field_label("dry_run"), "演习模式");
        assert_eq!(field_label("tables"), "删除明细");
        assert_eq!(field_label("subtask_count"), "子任务数");
        // —— 第三轮批量补齐 ——
        assert_eq!(field_label("channel_type"), "渠道");
        assert_eq!(field_label("events"), "订阅事件");
        assert_eq!(field_label("project_ids"), "项目");
        assert_eq!(field_label("secret"), "密钥");
        assert_eq!(field_label("is_active"), "启用状态");
        assert_eq!(field_label("status_ids"), "关联状态");
        assert_eq!(field_label("category"), "状态分类");
        assert_eq!(field_label("start_date"), "开始日期");
        assert_eq!(field_label("end_date"), "结束日期");
        assert_eq!(field_label("deferred"), "顺延任务数");
        assert_eq!(field_label("bytes"), "字节数");
        assert_eq!(field_label("grantee_type"), "授权对象类型");
        assert_eq!(field_label("grantee_name"), "授权对象");
        assert_eq!(field_label("wiki_title"), "文档标题");
        assert_eq!(field_label("format"), "格式");
        assert_eq!(field_label("key_prefix"), "密钥前缀");
        assert_eq!(field_label("display_name"), "显示名");
        assert_eq!(field_label("email"), "邮箱");
        assert_eq!(field_label("password"), "密码");
        assert_eq!(field_label("departments"), "所属部门");
        assert_eq!(field_label("file_name"), "文件名");
        assert_eq!(field_label("enabled"), "启用");
        assert_eq!(field_label("host"), "SMTP 服务器");
        assert_eq!(field_label("email_notify_enabled"), "邮件通知");
        assert_eq!(field_label("exported_rows"), "导出行数");
        assert_eq!(field_label("masked"), "已脱敏");
        assert_eq!(field_label("rule"), "规则");
        assert_eq!(field_label("reason"), "原因");
        assert_eq!(field_label("body"), "内容");
        assert_eq!(field_label("template_name"), "模板");
        assert_eq!(field_label("project_key"), "项目标识");
        assert_eq!(field_label("auto"), "自动登记");
        assert_eq!(field_label("account"), "账号");
        assert_eq!(field_label("system_role"), "系统角色");
        assert_eq!(field_label("some_custom_key"), "some_custom_key");
    }

    // ---------- scalar_text ----------

    #[test]
    fn scalar_text_handles_scalars() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        assert_eq!(scalar_text(&Value::Null, "title", &maps), "未设置");
        assert_eq!(scalar_text(&json!(true), "require_approval_on_done_back", &maps), "是");
        assert_eq!(scalar_text(&json!(false), "x", &maps), "否");
        assert_eq!(scalar_text(&json!(3), "hours", &maps), "3");
        assert_eq!(scalar_text(&json!("进行中"), "x", &maps), "进行中");
        // rfc3339 时间串 → 紧凑格式
        assert_eq!(scalar_text(&json!("2026-10-02T08:30:00Z"), "deleted_at", &maps), "2026-10-02 08:30");
        // 嵌套对象 → 空串(留在高级详情看原始 JSON)
        assert_eq!(scalar_text(&json!({"a": 1}), "x", &maps), "");
    }

    #[test]
    fn scalar_text_resolves_ids_and_degrades_missing() {
        let status_id = Uuid::new_v4();
        let user_id = Uuid::new_v4();
        let task_id = Uuid::new_v4();
        let ghost_id = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.status.insert(status_id, "进行中".to_string());
        owned.user.insert(user_id, "张三".to_string());
        owned.task.insert(task_id, ("PKV-7".to_string(), "修 Bug".to_string(), Uuid::new_v4()));
        let maps = owned.borrow();
        assert_eq!(scalar_text(&json!(status_id.to_string()), "to_status_id", &maps), "进行中");
        assert_eq!(scalar_text(&json!(user_id.to_string()), "assignee_id", &maps), "张三");
        assert_eq!(scalar_text(&json!(task_id.to_string()), "parent_task_id", &maps), "PKV-7 \"修 Bug\"");
        // 查不到的 ID → 「未知引用 (前8位)」：不武断说人已经删除
        let expect = format!("未知引用 ({})", &ghost_id.to_string()[..8]);
        assert_eq!(scalar_text(&json!(ghost_id.to_string()), "milestone_id", &maps), expect);
        // 去掉白名单后，任何 key 都按 UUID 归属解析（新字段不再需要改这里）
        assert_eq!(scalar_text(&json!(user_id.to_string()), "owner_id", &maps), "张三");
        assert_eq!(scalar_text(&json!(status_id.to_string()), "some_new_status", &maps), "进行中");
    }

    #[test]
    fn scalar_text_translates_rule_enums_by_key() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        // 流转规则五维:值中文化
        assert_eq!(scalar_text(&json!("allow"), "action", &maps), "允许");
        assert_eq!(scalar_text(&json!("block"), "action", &maps), "禁止");
        assert_eq!(scalar_text(&json!("require_handover"), "action", &maps), "需交接单");
        assert_eq!(scalar_text(&json!("allow_incomplete_subtasks"), "action", &maps), "允许子任务未完成");
        assert_eq!(scalar_text(&json!("todo"), "from_category", &maps), "待办");
        assert_eq!(scalar_text(&json!("done"), "to_category", &maps), "已完成");
        assert_eq!(scalar_text(&json!("manager"), "project_role", &maps), "负责人");
        assert_eq!(scalar_text(&json!("reviewer"), "task_relation", &maps), "评审人");
        // 同样的值落在其他 key 下不误翻(普通文本原样)
        assert_eq!(scalar_text(&json!("allow"), "title", &maps), "allow");
        assert_eq!(scalar_text(&json!("done"), "summary_text", &maps), "done");
        // 对应 key 下的未知值也原样
        assert_eq!(scalar_text(&json!("unknown_action"), "action", &maps), "unknown_action");
        // —— 第三轮:状态分类 category 复用同一口径 ——
        assert_eq!(scalar_text(&json!("active"), "category", &maps), "进行中");
        assert_eq!(scalar_text(&json!("review"), "category", &maps), "评审中");
        // —— Webhook 渠道/密钥操作 ——
        assert_eq!(scalar_text(&json!("dingtalk"), "channel_type", &maps), "钉钉");
        assert_eq!(scalar_text(&json!("feishu"), "channel_type", &maps), "飞书");
        assert_eq!(scalar_text(&json!("wecom"), "channel_type", &maps), "企业微信");
        assert_eq!(scalar_text(&json!("generic"), "channel_type", &maps), "通用");
        assert_eq!(scalar_text(&json!("cleared"), "secret", &maps), "已清除");
        assert_eq!(scalar_text(&json!("rotated"), "secret", &maps), "已轮换");
        // —— 格式 / 授权对象类型 ——
        assert_eq!(scalar_text(&json!("md"), "format", &maps), "Markdown");
        assert_eq!(scalar_text(&json!("csv"), "format", &maps), "CSV");
        assert_eq!(scalar_text(&json!("user"), "grantee_type", &maps), "用户");
        assert_eq!(scalar_text(&json!("department"), "grantee_type", &maps), "部门");
        // dingtalk 落在其他 key 下不误翻
        assert_eq!(scalar_text(&json!("dingtalk"), "title", &maps), "dingtalk");
        // —— 系统角色 ——
        assert_eq!(scalar_text(&json!("super_admin"), "system_role", &maps), "超级管理员");
        assert_eq!(scalar_text(&json!("user"), "system_role", &maps), "普通用户");
        // —— bug 关闭结论 ——
        assert_eq!(scalar_text(&json!("fixed"), "resolution", &maps), "已修复");
        assert_eq!(scalar_text(&json!("deferred"), "resolution", &maps), "暂缓");
        assert_eq!(scalar_text(&json!("wontfix"), "resolution", &maps), "不予修复");
        assert_eq!(scalar_text(&json!("duplicate"), "resolution", &maps), "重复");
        assert_eq!(scalar_text(&json!("unreproducible"), "resolution", &maps), "无法复现");
        // fixed 落在其他 key 下不误翻
        assert_eq!(scalar_text(&json!("fixed"), "title", &maps), "fixed");
    }

    #[test]
    fn scalar_text_purge_tables_lists_only_nonempty() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        // 只列 count>0 的表,格式「表名(行数)」
        let tables = json!([
            {"table": "tasks", "count": 2, "cascade": false},
            {"table": "task_comments", "count": 0, "cascade": false},
            {"table": "notifications", "count": 9, "cascade": false},
        ]);
        assert_eq!(scalar_text(&tables, "tables", &maps), "tasks(2)、notifications(9)");
        // 全 0 行 → 明确说明
        let empty = json!([{"table": "tasks", "count": 0, "cascade": false}]);
        assert_eq!(scalar_text(&empty, "tables", &maps), "各表 0 行");
        // 其他 key 下的对象数组仍走原逻辑(对象元素→空串,顿号拼接)
        let objs = json!([{"a": 1}, {"b": 2}]);
        assert_eq!(scalar_text(&objs, "whatever", &maps), "、");
    }

    #[test]
    fn scalar_text_array_joins_resolved_items() {
        let p1 = Uuid::new_v4();
        let p2 = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.period.insert(p1, "Sprint 1".to_string());
        owned.period.insert(p2, "Sprint 2".to_string());
        let maps = owned.borrow();
        assert_eq!(scalar_text(&json!([p1.to_string(), p2.to_string()]), "period_ids", &maps), "Sprint 1、Sprint 2");
    }

    #[test]
    fn scalar_text_resolves_status_and_project_id_arrays() {
        let s1 = Uuid::new_v4();
        let proj = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.status.insert(s1, "待评审".to_string());
        owned.project.insert(proj, ("支付中台".to_string(), "PAY".to_string()));
        let maps = owned.borrow();
        assert_eq!(scalar_text(&json!([s1.to_string()]), "status_ids", &maps), "待评审");
        assert_eq!(scalar_text(&json!([proj.to_string()]), "project_ids", &maps), "支付中台 (PAY)");
        // 空数组 → 空串(diff_display 会跳过该行)
        assert_eq!(scalar_text(&json!([]), "project_ids", &maps), "");
    }

    #[test]
    fn diff_display_webhook_created_fully_chinese() {
        let proj = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.project.insert(proj, ("支付中台".to_string(), "PAY".to_string()));
        let maps = owned.borrow();
        let mut row = row("webhook", "webhook_created");
        row.diff = Some(json!({
            "events": ["task.status_changed", "task.review_requested", "alert.raised"],
            "project_ids": [proj.to_string()],
            "channel_type": "dingtalk",
        }));
        let items = build_diff_display(&row, &maps);
        let mut rendered: Vec<(String, String)> = items.into_iter().map(|i| (i.label, i.value)).collect();
        // 断言内容与顺序无关:serde_json 的 Map 在 preserve_order feature 下是插入序,
        // 否则是 key 字母序(多 crate 一起编译时 feature unification 可能把它打开)。
        rendered.sort();
        assert_eq!(
            rendered,
            vec![
                ("渠道".to_string(), "钉钉".to_string()),
                ("订阅事件".to_string(), "任务状态变更、任务评审请求、告警触发".to_string()),
                ("项目".to_string(), "支付中台 (PAY)".to_string()),
            ]
        );
    }

    #[test]
    fn diff_display_skips_changed_key() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut row = row("webhook", "webhook_updated");
        row.diff = Some(json!({
            "changed": ["events", "is_active"],
            "events": ["task.created"],
            "is_active": false,
        }));
        let items = build_diff_display(&row, &maps);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, vec!["订阅事件", "启用状态"]); // changed(字段名列表)与逐行展示冗余,不显示
    }

    // ---------- build_diff_display ----------

    #[test]
    fn diff_display_empty_without_diff() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let r = row("task", "update");
        assert!(build_diff_display(&r, &maps).is_empty());
    }

    #[test]
    fn diff_display_flat_kv_with_labels_and_skips() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut r = row("project", "update");
        r.diff = Some(json!({
            "name": "朴捷",
            "grantee_id": Uuid::new_v4().to_string(), // SKIP_KEYS
            "weird_key": "原样",
            "matrix": {"a": {"b": 1}} // 嵌套对象(非 before/after)跳过
        }));
        let items = build_diff_display(&r, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("名称", "朴捷"), ("weird_key", "原样")]));
    }

    #[test]
    fn diff_display_top_level_before_after_objects_skip_equal_fields() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut r = row("work_log", "updated");
        r.diff = Some(json!({
            "before": {"hours": 2, "work_date": "2026-09-30"},
            "after": {"hours": 3, "work_date": "2026-09-30"}
        }));
        // hours 变化 → 一条;work_date 相等 → 跳过
        let items = build_diff_display(&r, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("工时(小时)", "2 → 3")]));
    }

    #[test]
    fn diff_display_top_level_before_after_scalars_become_content() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut r = row("wiki", "update");
        r.diff = Some(json!({"before": "旧内容", "after": "新内容"}));
        let items = build_diff_display(&r, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("内容", "旧内容 → 新内容")]));
    }

    #[test]
    fn diff_display_per_field_before_after_objects() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut r = row("work_log", "updated");
        r.diff = Some(json!({
            "hours": {"before": 2, "after": 3},
            "work_date": {"before": "2026-09-30", "after": "2026-10-01"}
        }));
        let items = build_diff_display(&r, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("工时(小时)", "2 → 3"), ("工时日期", "2026-09-30 → 2026-10-01")]));
    }

    #[test]
    fn collect_uuids_walks_nested_diff_without_recursion() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let v = json!({
            "before": {"assignee_id": a.to_string()},
            "after": {"reviewer_id": [b.to_string()]},
            "_names": {a.to_string(): "老王"} // key 是快照索引，不当引用收集
        });
        let mut ids = BTreeSet::new();
        collect_uuids(&v, &mut ids);
        assert_eq!(ids, BTreeSet::from([a, b]));
    }

    #[test]
    fn snapshot_names_keep_readable_after_user_is_gone() {
        let uid = Uuid::new_v4();
        let mut r = row("task", "update");
        r.diff = Some(json!({
            "assignee_id": {"before": null, "after": uid.to_string()},
            "_names": {uid.to_string(): "老王"}
        }));
        let names = snapshot_names(&r);
        assert_eq!(names.get(&uid).map(String::as_str), Some("老王"));

        // 模拟 enrich 的逐行合并：查库表为空，快照补上后 diff_display 仍读得出人名。
        let mut owned = TestMaps::default();
        owned.user.extend(names);
        let maps = owned.borrow();
        let items = build_diff_display(&r, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("负责人", "未设置 → 老王")]));
    }

    #[test]
    fn diff_display_values_spreads_custom_field_names() {
        let pid = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.custom_field.insert((pid, "env".to_string()), "环境".to_string());
        let maps = owned.borrow();
        let mut r = row("custom_fields", "values_upserted");
        r.project_id = Some(pid);
        r.diff = Some(json!({"values": {"env": "prod", "unknown_key": "x"}}));
        let items = build_diff_display(&r, &maps);
        // 已收录 field_key → 字段名;未收录 → 原样
        assert_eq!(as_pairs(&items), sorted(vec![("环境", "prod"), ("unknown_key", "x")]));
    }

    // ---------- compose_change_receipt (L1 变更回执) ----------

    #[test]
    fn receipt_resolves_assignee_uuid_to_names() {
        let old_id = Uuid::new_v4();
        let new_id = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.user.insert(old_id, "李四".to_string());
        owned.user.insert(new_id, "张三".to_string());
        let maps = owned.borrow();
        let diff = json!({"assignee_id": new_id.to_string()}).as_object().unwrap().clone();
        let old = json!({"assignee_id": old_id.to_string()});
        let items = compose_change_receipt(&diff, &old, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("负责人", "李四 → 张三")]));
    }

    #[test]
    fn receipt_drops_noop_and_skip_keys() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let diff = json!({
            "title": "没变的标题",          // 与 old 相同 → 不进回执
            "project_id": Uuid::new_v4().to_string(), // SKIP_KEYS
            "description": "新描述"
        })
        .as_object()
        .unwrap()
        .clone();
        let old = json!({"title": "没变的标题", "description": "旧描述"});
        let items = compose_change_receipt(&diff, &old, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("描述", "旧描述 → 新描述")]));
    }

    #[test]
    fn receipt_clips_long_values() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let long_old = "旧".repeat(200);
        let long_new = "新".repeat(200);
        let diff = json!({"description": long_new}).as_object().unwrap().clone();
        let old = json!({"description": long_old});
        let items = compose_change_receipt(&diff, &old, &maps);
        assert_eq!(items.len(), 1);
        // 单侧 80 字符 + 省略号
        let expect = format!("{}… → {}…", "旧".repeat(80), "新".repeat(80));
        assert_eq!(items[0].value, expect);
    }

    #[test]
    fn receipt_period_ids_reordered_is_not_a_change() {
        let p1 = Uuid::new_v4();
        let p2 = Uuid::new_v4();
        let p3 = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.period.insert(p1, "Sprint 1".to_string());
        owned.period.insert(p2, "Sprint 2".to_string());
        owned.period.insert(p3, "Sprint 3".to_string());
        let maps = owned.borrow();
        // 乱序等价 → resolve 后文本相同 → 不进回执;真正新增 p3 才进
        let diff = json!({"period_ids": [p2.to_string(), p1.to_string(), p3.to_string()]}).as_object().unwrap().clone();
        let old_same = json!({"period_ids": [p1.to_string(), p2.to_string(), p3.to_string()]});
        assert!(compose_change_receipt(&diff, &old_same, &maps).is_empty());
        let old_less = json!({"period_ids": [p1.to_string(), p2.to_string()]});
        let items = compose_change_receipt(&diff, &old_less, &maps);
        assert_eq!(as_pairs(&items), sorted(vec![("周期", "Sprint 1、Sprint 2 → Sprint 2、Sprint 1、Sprint 3")]));
    }

    // ---------- build_human_summary ----------

    #[test]
    fn human_summary_status_transition_template() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let r = row("task", "status_transition");
        let got = human_summary(&r, &maps, &Some("待办".into()), &Some("进行中".into()), &None);
        assert_eq!(got, "Admin 把状态从「待办」改为「进行中」 PKV-1 \"示例任务\"");
    }

    #[test]
    fn human_summary_fallback_uses_writer_summary() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        // 无专门模板的 module/action(如 transition_rules/rule_matrix_apply)→ 用写入点的人话 summary,
        // 不再出现「执行了 transition_rules rule_matrix_apply」这种开发者文案
        let mut r = row("transition_rules", "rule_matrix_apply");
        r.target_type = "project".to_string();
        r.summary = "应用矩阵策略,重建 6 条流转规则".to_string();
        let names = SummaryNames {
            actor_name: "Admin".to_string(),
            project_name: Some("PKV验证项目".to_string()),
            ..Default::default()
        };
        let got = build_human_summary(&r, &names, &maps);
        assert_eq!(got, "Admin 应用矩阵策略,重建 6 条流转规则");
    }

    #[test]
    fn human_summary_assign_with_and_without_name() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let r = row("task", "assign");
        assert_eq!(human_summary(&r, &maps, &None, &None, &Some("张三".into())), "Admin 分配给 张三 PKV-1 \"示例任务\"");
        assert_eq!(human_summary(&r, &maps, &None, &None, &None), "Admin 分配了负责人 PKV-1 \"示例任务\"");
    }

    #[test]
    fn human_summary_wiki_save_includes_version_span() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut r = row("wiki", "save");
        r.target_type = "wiki".to_string();
        r.diff = Some(json!({"from_version": 12, "to_version": 15}));
        r.snapshot = Some(json!({"wiki_title": "设计稿"}));
        let names = SummaryNames {
            actor_name: "Admin".to_string(),
            ..Default::default()
        };
        let got = build_human_summary(&r, &names, &maps);
        assert_eq!(got, "Admin 修改了文档内容（v12 → v15） 《设计稿》");
    }

    #[test]
    fn human_summary_agent_prefix_for_mcp_source() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut r = row("task", "create");
        r.request_source = "mcp".to_string();
        r.agent_info = Some(json!({"name": "claude"}));
        assert_eq!(human_summary(&r, &maps, &None, &None, &None), "claude 创建了任务 PKV-1 \"示例任务\"");
    }

    #[test]
    fn human_summary_task_move_resolves_parents() {
        let parent = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.task.insert(parent, ("PKV-3".to_string(), "父任务".to_string(), Uuid::new_v4()));
        let maps = owned.borrow();
        let mut r = row("task", "move");
        r.diff = Some(json!({"from_parent_id": "", "to_parent_id": parent.to_string()}));
        assert_eq!(human_summary(&r, &maps, &None, &None, &None), "Admin 把任务从「顶层」移动到「PKV-3 \"父任务\"」 PKV-1 \"示例任务\"");
    }

    #[test]
    fn human_summary_task_move_falls_back_when_parent_unknown() {
        let owned = TestMaps::default();
        let maps = owned.borrow();
        let mut r = row("task", "move");
        // from 是不在 map 里的 UUID(resolve 失败),to 是顶层 → 任一缺失即整体降级
        r.diff = Some(json!({"from_parent_id": Uuid::new_v4().to_string(), "to_parent_id": ""}));
        assert_eq!(human_summary(&r, &maps, &None, &None, &None), "Admin 移动了任务 PKV-1 \"示例任务\"");
    }

    #[test]
    fn human_summary_custom_fields_lists_names() {
        let pid = Uuid::new_v4();
        let mut owned = TestMaps::default();
        owned.custom_field.insert((pid, "env".to_string()), "环境".to_string());
        let maps = owned.borrow();
        let mut r = row("custom_fields", "values_upserted");
        r.project_id = Some(pid);
        r.diff = Some(json!({"values": {"env": "prod", "other": 1}}));
        let got = human_summary(&r, &maps, &None, &None, &None);
        // values 的 key 顺序不定,断言片段
        assert!(got.starts_with("Admin 更新了自定义字段（"), "got: {got}");
        assert!(got.contains("环境"), "got: {got}");
        assert!(got.contains("other"), "got: {got}");
        assert!(got.ends_with(" PKV-1 \"示例任务\""), "got: {got}");
    }

    // ---------- extract_names_from_json / csv_escape ----------

    #[test]
    fn extract_names_reads_diff_status_and_snapshot_assignee() {
        let from_id = Uuid::new_v4();
        let to_id = Uuid::new_v4();
        let uid = Uuid::new_v4();
        let mut status = HashMap::new();
        status.insert(from_id, "待办".to_string());
        status.insert(to_id, "进行中".to_string());
        let mut user = HashMap::new();
        user.insert(uid, "张三".to_string());
        let mut r = row("task", "status_transition");
        r.diff = Some(json!({"from_status_id": from_id.to_string(), "to_status_id": to_id.to_string()}));
        r.snapshot = Some(json!({"assignee_id": uid.to_string()}));
        let (from, to, assignee) = extract_names_from_json(&r, &status, &user);
        assert_eq!(from.as_deref(), Some("待办"));
        assert_eq!(to.as_deref(), Some("进行中"));
        assert_eq!(assignee.as_deref(), Some("张三"));
    }

    #[test]
    fn csv_escape_quotes_special_chars() {
        assert_eq!(csv_escape("plain".to_string()), "plain");
        assert_eq!(csv_escape("a,b".to_string()), "\"a,b\"");
        assert_eq!(csv_escape("say \"hi\"".to_string()), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_escape("line\nbreak".to_string()), "\"line\nbreak\"");
    }

    // ───────── resolve_actor_name：操作人显示名 ─────────

    #[test]
    fn resolve_actor_name_prefers_resolved_display_name() {
        let r = row("project", "member_add");
        let mut user = HashMap::new();
        user.insert(r.actor_user_id, "张三".to_string());
        assert_eq!(resolve_actor_name(&r, &user), "张三");
    }

    #[test]
    fn resolve_actor_name_labels_bootstrap_as_system() {
        // 建首个超管这类引导操作把 actor 写成 nil UUID，它不是「某个用户」
        let mut r = row("users", "create");
        r.actor_user_id = Uuid::nil();
        r.request_source = "system".to_string();
        assert_eq!(resolve_actor_name(&r, &HashMap::new()), "系统");

        // request_source 是 system 且 actor 查不到（非 nil）同样归为系统
        let mut r2 = row("users", "create");
        r2.request_source = "system".to_string();
        assert_eq!(resolve_actor_name(&r2, &HashMap::new()), "系统");
    }

    #[test]
    fn resolve_actor_name_never_leaks_raw_uuid() {
        // 回归：用户被硬删后查不到名字，以前会 `to_string()` 出一串裸 UUID
        // （实测 2026-10-02: 577 条日志里 11 条如此）
        let r = row("auth", "api_key_revoked");
        let got = resolve_actor_name(&r, &HashMap::new());
        assert_eq!(got, "已注销用户");
        assert_ne!(got, r.actor_user_id.to_string());
        assert!(!got.contains(&r.actor_user_id.to_string()), "不得回退成裸 UUID");
    }

    // ───────── bucket_risk_counts：风险归桶 ─────────

    #[cfg(feature = "enterprise")]
    fn empty_risk_ctx<'a>(status: &'a HashMap<Uuid, String>, orders: &'a HashMap<Uuid, i32>, roles: &'a HashMap<(Uuid, Uuid), String>, worklogs: &'a HashSet<Uuid>) -> risk::RiskContext<'a> {
        risk::RiskContext {
            status_categories: status,
            status_orders: orders,
            member_roles: roles,
            tasks_with_worklogs: worklogs,
        }
    }

    #[cfg(feature = "enterprise")]
    #[test]
    fn bucket_risk_counts_skips_low_and_medium_rows_entirely() {
        // 回归：Medium 行曾在 match 之前 or_default() 出一个 (0,0) 空桶，
        // 于是 stats 的 TOP3 里混进「未关联项目 · 0」这种没有数字的行。
        // auth/api_key_revoked 命中 H13 Medium，且 project_id 本来就是 None。
        let r = row("auth", "api_key_revoked");
        assert_eq!(r.project_id, None);

        let (status, orders, roles, worklogs) = (HashMap::new(), HashMap::new(), HashMap::new(), HashSet::new());
        let ctx = empty_risk_ctx(&status, &orders, &roles, &worklogs);
        let (high, critical, buckets) = bucket_risk_counts(&[r], &ctx, &crate::modules::audit::rule_ignores::IgnoreSet::default());

        assert_eq!((high, critical), (0, 0));
        assert!(buckets.is_empty(), "Medium 行不得产生任何桶，实际 {:?}", buckets);
    }

    #[cfg(feature = "enterprise")]
    #[test]
    fn bucket_risk_counts_groups_high_and_critical_by_project() {
        let p1 = Uuid::new_v4();
        let p2 = Uuid::new_v4();

        let mut crit = row("project", "logical_delete"); // H1 Critical
        crit.project_id = Some(p1);

        let mut high_same = row("webhook", "webhook_created"); // H19 High
        high_same.project_id = Some(p1);

        let mut high_unlinked = row("webhook", "webhook_deleted"); // H19 High
        high_unlinked.project_id = None;

        let mut medium_only = row("wiki", "delete"); // H16 Medium
        medium_only.project_id = Some(p2);

        let (status, orders, roles, worklogs) = (HashMap::new(), HashMap::new(), HashMap::new(), HashSet::new());
        let ctx = empty_risk_ctx(&status, &orders, &roles, &worklogs);
        let (high, critical, buckets) = bucket_risk_counts(&[crit, high_same, high_unlinked, medium_only], &ctx, &crate::modules::audit::rule_ignores::IgnoreSet::default());

        assert_eq!(critical, 1);
        assert_eq!(high, 2);
        assert_eq!(buckets.get(&Some(p1)), Some(&(1, 1)), "p1 应有 1 high + 1 critical");
        assert_eq!(buckets.get(&None), Some(&(1, 0)), "未关联项目桶应保留（它真的有 high）");
        assert_eq!(buckets.get(&Some(p2)), None, "只有 Medium 的项目不得进榜");
        assert_eq!(buckets.len(), 2, "只有真的有 high/critical 的项目才配出现在桶里");
    }
}
