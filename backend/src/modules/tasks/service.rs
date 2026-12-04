//! 任务用例：分页查询、两层子任务、逻辑删除和操作日志事务。

use chrono::{DateTime, NaiveDate, Utc};
use projecty_entity::{
    labels, milestones, notifications, periods, project_statuses, project_transition_rules, projects, task_dependencies, task_handovers, task_labels, task_periods, tasks, users, work_logs,
};
use rust_decimal::Decimal;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, IntoActiveModel, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, QueryTrait, Select, SelectModel, SelectorRaw, Set, Statement, TransactionTrait,
    sea_query::{Expr, Order, PostgresQueryBuilder},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use uuid::Uuid;

use crate::{
    application::{authz, optimistic_lock, task_rules},
    domain::{
        permissions::{EffectiveProjectRole, SystemRole},
        tasks::NewTaskParent,
    },
    http::extractors::{CurrentUser, RequestSource, TaskKey, UserType},
    modules::handovers::service::{self as handover_service, HandoverError},
    modules::notifications::service as notification_service,
    modules::periods::service as period_service,
    // purge 清单的行结构与项目 purge 同型,直接复用,不在任务侧另起一套。
    modules::projects::service::PurgeTableCount,
};

#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    #[error("任务不存在")]
    NotFound,
    #[error("没有项目任务操作权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("当前操作不允许：{0}")]
    Conflict(String),
    /// 乐观锁：请求基于旧版本，或未携带版本条件（docs/21 D5）。
    #[error("{0}")]
    VersionConflict(String),
    #[error("{0}")]
    ForbiddenAction(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("数据序列化错误：{0}")]
    Serialization(#[from] serde_json::Error),
}

/// 判断 DbErr 是否为 client_request_id 唯一索引冲突（docs/21 第 3 层的并发兜底）。
fn is_client_request_id_conflict(error: &sea_orm::DbErr) -> bool {
    error.to_string().contains("tasks_client_request_id_key")
}

/// 把乐观锁失败映射成任务错误（docs/21 第 4 层）。
fn map_lock_error(error: optimistic_lock::LockError) -> TaskError {
    match error {
        optimistic_lock::LockError::NotFound => TaskError::NotFound,
        optimistic_lock::LockError::Missing => TaskError::VersionConflict("缺少版本条件：请先读取最新数据，把 updated_at 原样作为 expected_updated_at 传回".to_owned()),
        optimistic_lock::LockError::Conflict => TaskError::VersionConflict("数据已被他人修改，请重新读取后重试".to_owned()),
        optimistic_lock::LockError::Database(error) => TaskError::Database(error),
    }
}

#[derive(Debug, Deserialize)]
pub struct ListTasksQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    pub status_id: Option<Uuid>,
    pub parent_task_id: Option<Uuid>,
    pub task_type: Option<String>,
    /// 标题或任务编号模糊匹配。
    pub keyword: Option<String>,
    pub assignee_id: Option<Uuid>,
    /// true=只看未分配负责人的任务。
    pub unassigned: Option<bool>,
    pub priority: Option<String>,
    pub milestone_id: Option<Uuid>,
    pub label_id: Option<Uuid>,
    /// 只看关联到该周期的任务。
    pub period_id: Option<Uuid>,
    /// true=只看已逾期(截止时间已过且状态未到完成类)。
    pub overdue: Option<bool>,
    /// true=只看 7 天内到期且未完成的任务。
    pub due_soon: Option<bool>,
    /// true=只看被阻塞(存在未完成前置任务),false=只看可推进(无未完成前置)。
    pub blocked: Option<bool>,
}

impl ListTasksQuery {
    fn normalized(&self) -> (u64, u64) {
        let page = self.page.unwrap_or(1).max(1);
        let page_size = self.page_size.unwrap_or(30).clamp(1, 100);
        (page, page_size)
    }

    fn keyword(&self) -> Option<String> {
        let keyword = self.keyword.as_deref()?.trim().to_owned();
        if keyword.is_empty() {
            return None;
        }
        Some(keyword.chars().take(100).collect())
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateTaskRequest {
    pub title: String,
    pub description: Option<String>,
    pub priority: Option<String>,
    pub task_type: Option<String>,
    pub status_id: Option<Uuid>,
    pub assignee_id: Option<Uuid>,
    pub reviewer_id: Option<Uuid>,
    pub start_at: Option<DateTime<Utc>>,
    pub due_at: Option<DateTime<Utc>>,
    pub parent_task_id: Option<Uuid>,
    pub milestone_id: Option<Uuid>,
    /// 预估工时(小时),agent 拆任务时自动预估落账,人只审不填。
    pub estimated_hours: Option<Decimal>,
    /// 创建时关联的周期集合。
    #[serde(default)]
    pub period_ids: Vec<Uuid>,
    /// 创建幂等键（docs/21）：发起方（Agent/前端/import_tasks）持有，重试或两 Agent
    /// 同意图建同一个任务时传同一个 id，后到者 409 + 已建 task_key，而非再插一条。
    #[serde(default)]
    pub client_request_id: Option<String>,
}

// Serialize 是为 L2 审批闸：payload 原样存进 pending_changes，批准时反序列化重放。
// 全字段 skip_serializing_if 保证 double_option 语义 JSON 往返 faithful（缺省=不改 / null=清空）。
#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateTaskRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    // 描述同样用双层 Option:缺省=不修改,显式 null=清空。
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub description: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_type: Option<String>,
    // 双层 Option:字段缺省=不修改,显式 null=清空,配合 double_option 反序列化。
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub assignee_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub reviewer_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub start_at: Option<Option<DateTime<Utc>>>,
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub due_at: Option<Option<DateTime<Utc>>>,
    /// 变更任务归属:null=脱离父任务转为主任务,Some=挂靠到指定根任务。
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub parent_task_id: Option<Option<Uuid>>,
    /// 里程碑关联:null=解除关联,Some=挂到指定里程碑。
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub milestone_id: Option<Option<Uuid>>,
    /// 预估工时:缺省=不修改,显式 null=清空,数值=重估。
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub estimated_hours: Option<Option<Decimal>>,
    /// 关闭结论（与状态正交）：缺省=不修改；值=在完成列内修正（仅 bug 且位于完成列）；
    /// 显式 null 拒绝——清空由「离开完成列」自动完成，不允许手动清。
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub resolution: Option<Option<String>>,
    /// 周期关联整组替换:缺省=不修改,数组=目标集合(空数组=清空全部)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_ids: Option<Vec<Uuid>>,
    /// 乐观锁：请求方读到的 `updated_at`，原样回传（docs/21 D4）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_updated_at: Option<DateTime<Utc>>,
}

/// 把 JSON null 与字段缺失区分开:缺失走 serde default 得 None(不改),null 得 Some(None)(清空)。
fn double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

#[derive(Debug, Deserialize)]
pub struct TransitionTaskRequest {
    pub status_id: Uuid,
    /// 转入完成类状态时汇报的实际工时;缺省回退预估工时,仍无则不落账。
    pub actual_hours: Option<Decimal>,
    /// 自动落账工时的说明;缺省用默认文案。
    pub work_log_note: Option<String>,
    /// 关闭结论：仅 bug 转入完成列时有意义，缺省回退「原值 ?? fixed」。
    #[serde(default)]
    pub resolution: Option<String>,
    /// 乐观锁：请求方读到的 `updated_at`，原样回传（docs/21 D4）。
    #[serde(default)]
    pub expected_updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct MoveTaskRequest {
    pub status_id: Uuid,
    /// 目标列内下标,从 0 开始,超出列长时落尾。
    pub position: u64,
    /// 转入完成类状态时汇报的实际工时;缺省回退预估工时,仍无则不落账。
    pub actual_hours: Option<Decimal>,
    /// 自动落账工时的说明;缺省用默认文案。
    pub work_log_note: Option<String>,
    /// 关闭结论：仅 bug 转入完成列时有意义，缺省回退「原值 ?? fixed」。
    #[serde(default)]
    pub resolution: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteTaskRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TaskView {
    pub id: Uuid,
    pub task_key: String,
    pub project_id: Uuid,
    pub parent_task_id: Option<Uuid>,
    pub task_number: i64,
    pub title: String,
    pub description: Option<String>,
    pub priority: String,
    pub task_type: String,
    /// 关闭结论：仅 bug 位于完成列时非空（fixed/deferred/wontfix/duplicate/unreproducible）。
    pub resolution: Option<String>,
    pub status_id: Uuid,
    pub position: i64,
    pub assignee_id: Option<Uuid>,
    pub assignee_name: Option<String>,
    pub reviewer_id: Option<Uuid>,
    pub reviewer_name: Option<String>,
    pub reporter_id: Uuid,
    pub start_at: Option<DateTime<Utc>>,
    pub due_at: Option<DateTime<Utc>>,
    pub milestone_id: Option<Uuid>,
    /// 里程碑显示名; 由后端从 milestones 表 enrich, 避免前端再跳一次请求。
    pub milestone_name: Option<String>,
    /// 预估工时(小时),与实际工时(work_logs 流水)对照成「预估 vs 实际」。
    pub estimated_hours: Option<Decimal>,
    pub labels: Vec<LabelLite>,
    pub periods: Vec<PeriodLite>,
    /// 子任务统计(看板卡片进度展示用),根任务才有意义,子任务恒为 0。
    pub subtask_total: i64,
    pub subtask_done: i64,
    /// 依赖阻塞统计(看板/列表阻塞徽标用):未完成前置数 / 被本任务阻塞且未完成的后续数。
    /// 「未完成」对齐 list_project_dependencies 的 is_done 语义(状态 category='done' 才算完成, canceled 不算)。
    pub blocked_by_open_count: i64,
    pub blocks_open_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// L1 变更回执:仅 MCP/OpenAPI 来源的 update 响应附带「字段: 旧值 → 新值」可读明细,
    /// Agent 原样转告发起人做变更确认;web 端及其他场景恒为 None 并跳过序列化(出参不变)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_receipt: Option<Vec<crate::modules::audit::service::DiffDisplayItem>>,
    /// L2 待审批：update 被「高危变更审批闸」拦下时非空（此时变更**未生效**，等审批）；
    /// 其余场景恒为 None 并跳过序列化。详见 `pending_change` 模块。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_change: Option<super::pending_change::PendingChangeSummary>,
}

#[derive(Debug, Serialize, Clone)]
pub struct LabelLite {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct PeriodLite {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    /// 周期足迹按开始日期排序用。
    pub start_date: Option<NaiveDate>,
    /// 非空表示任务已从该周期顺延出去。
    pub deferred_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct TaskListResponse {
    pub items: Vec<TaskView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}

#[derive(Debug, Deserialize)]
pub struct CrossProjectTasksQuery {
    /// assignee(默认)=我负责的,reporter=我创建的,reviewer=我评审的,all=可见项目全部。
    pub scope: Option<String>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    pub keyword: Option<String>,
    /// 只看某个项目(项目标识)。不传 = 可见项目全部。
    pub project_key: Option<String>,
    /// urgent/high/medium/low/none，精确匹配。
    pub priority: Option<String>,
    /// true=只看已逾期(截止时间已过且状态未到完成类)。
    pub overdue: Option<bool>,
    /// true=只看 7 天内到期且未完成的任务。
    pub due_soon: Option<bool>,
    /// true=只看被阻塞(存在未完成前置任务),false=只看可推进(无未完成前置)。
    pub blocked: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct TaskListItem {
    #[serde(flatten)]
    pub task: TaskView,
    pub project_key: String,
    pub project_name: String,
    pub status_name: String,
    /// 状态类别(todo/active/review/done/canceled),前端据此给状态胶囊着色。
    pub status_category: String,
}

#[derive(Debug, Serialize)]
pub struct CrossProjectTaskListResponse {
    pub items: Vec<TaskListItem>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}

/// 跨项目任务列表:可见项目集 = 直接成员 ∪ 部门授权闭包,再叠加 scope/关键词/逾期过滤。
pub async fn list_cross_project_tasks(db: &DatabaseConnection, current_user: &CurrentUser, query: &CrossProjectTasksQuery) -> Result<CrossProjectTaskListResponse, TaskError> {
    let scope = query.scope.as_deref().unwrap_or("assignee");
    let scope_column = match scope {
        "assignee" => Some(tasks::Column::AssigneeId),
        "reporter" => Some(tasks::Column::ReporterId),
        "reviewer" => Some(tasks::Column::ReviewerId),
        "all" => None,
        _ => {
            return Err(TaskError::InvalidInput("scope 必须是 assignee/reporter/reviewer/all".to_owned()));
        }
    };
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(30).clamp(1, 100);
    let keyword = query
        .keyword
        .as_deref()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(100).collect::<String>());
    let mut statement = tasks::Entity::find().filter(tasks::Column::DeletedAt.is_null());
    if let Some(column) = scope_column {
        statement = statement.filter(column.eq(current_user.user_id));
    }
    if !current_user.system_role.is_super_admin() {
        let visible = authz::visible_project_ids(db, current_user.user_id).await?;
        if visible.is_empty() {
            return Ok(CrossProjectTaskListResponse {
                items: Vec::new(),
                page,
                page_size,
                has_more: false,
                total: 0,
            });
        }
        statement = statement.filter(tasks::Column::ProjectId.is_in(visible));
    }
    if let Some(keyword) = keyword {
        let pattern = format!("%{}%", escape_like(&keyword));
        statement = statement.filter(Condition::any().add(tasks::Column::Title.like(&pattern)).add(tasks::Column::TaskKey.ilike(&pattern)));
    }
    // 限定单个项目：先按 key 解析，再收窄到它的 project_id。
    // 没有可见权限时不会报 404，而是叠加在 visible 过滤后自然空集 —— 不泄漏项目是否存在。
    let project_key = query
        .project_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(project_key) = project_key {
        let project = find_project(db, project_key).await?;
        statement = statement.filter(tasks::Column::ProjectId.eq(project.id));
    }
    if let Some(priority) = query.priority.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        const PRIORITIES: [&str; 5] = ["urgent", "high", "medium", "low", "none"];
        if !PRIORITIES.contains(&priority) {
            return Err(TaskError::InvalidInput(format!("priority 必须是 {PRIORITIES:?} 之一")));
        }
        statement = statement.filter(tasks::Column::Priority.eq(priority));
    }
    if query.overdue == Some(true) {
        statement = apply_overdue_cross_project(db, statement).await?;
    }
    if query.due_soon == Some(true) {
        statement = apply_due_soon_cross_project(db, statement).await?;
    }
    if let Some(blocked) = query.blocked {
        statement = apply_blocked_filter(statement, blocked);
    }
    let total = statement.clone().count(db).await?;
    // 排序唯一出口:跨项目列表 = 「该先做哪个」(未完成 → 优先级 → 到期 → 组内父先子后)。
    // 网页端 /tasks、工作台「我的任务」、客户端右栏「任务」都吃这一份顺序,前端不再自己排。
    let models = order_cross_project_tasks(statement.offset((page - 1) * page_size).limit(page_size + 1)).all(db).await?;
    let has_more = models.len() > page_size as usize;
    let models = models.into_iter().take(page_size as usize).collect::<Vec<_>>();
    let mut items: Vec<TaskView> = models.into_iter().map(TaskView::from).collect();
    hydrate_views(db, &mut items).await?;
    let items = hydrate_project_context(db, items).await?;
    Ok(CrossProjectTaskListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 跨项目任务列表的排序 —— 「该先做哪个」,不是「最近动过的在前」。
///
/// 键序(全部取**根任务**的值,父子成组不会被优先级拆散):
/// 1. 未完成在前:根任务状态类别 done/canceled 沉底;
/// 2. 优先级 urgent → high → medium → low → none;
/// 3. 到期近的在前,没有到期时间的排最后(`IS NULL` 标志位实现,sea-query 的 `Order` 没有 NULLS LAST);
/// 4. 组内父任务居首、子任务按 task_number;
/// 5. `tasks.id` 兜底 —— 分页要求同一 ORDER BY 可复现,否则同分任务翻页会重/漏。
///
/// ⚠️ 前 4 个键取的都是**根任务**的值 ⇒ 子任务自己更急/已完成,也不会把整组往上提或往下压;
/// 组的位置跟父任务走(父子成组是既有约定,不在这里打破)。
///
/// 根 = `COALESCE(tasks.parent_task_id, tasks.id)` 那行,相关子查询取值,
/// 不用自连接,既有 JOIN/筛选不受影响。
/// 注意 offset/limit 必须在传入前挂到 statement 上(from_raw_sql 之后再挂会丢)。
fn order_cross_project_tasks(statement: Select<tasks::Entity>) -> SelectorRaw<SelectModel<tasks::Model>> {
    let mut query = statement.into_query();
    apply_cross_project_order(&mut query);
    let (sql, values) = query.build(PostgresQueryBuilder);
    tasks::Entity::find().from_raw_sql(Statement::from_sql_and_values(DatabaseBackend::Postgres, &sql, values))
}

/// `order_cross_project_tasks` 的 ORDER BY 本体 —— 单独拆出来是为了能纯 SQL 断言键序
/// (项目没有 DB 级测试脚手架,只能拿 build 出来的语句文本当判据)。
fn apply_cross_project_order(query: &mut sea_orm::sea_query::SelectStatement) {
    const ROOT: &str = "COALESCE(tasks.parent_task_id, tasks.id)";
    // 优先级字面量跟 `normalize_priority` 的白名单一一对应,多出来的值(脏数据)排最后。
    let root_done = format!("(SELECT CASE WHEN ps.category IN ('done', 'canceled') THEN 1 ELSE 0 END FROM tasks r LEFT JOIN project_statuses ps ON ps.id = r.status_id WHERE r.id = {ROOT})");
    let root_priority = format!("(SELECT CASE r.priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 WHEN 'low' THEN 3 ELSE 4 END FROM tasks r WHERE r.id = {ROOT})");
    let root_due_is_null = format!("(SELECT CASE WHEN r.due_at IS NULL THEN 1 ELSE 0 END FROM tasks r WHERE r.id = {ROOT})");
    let root_due_at = format!("(SELECT r.due_at FROM tasks r WHERE r.id = {ROOT})");
    query
        .order_by_expr(Expr::cust(root_done), Order::Asc)
        .order_by_expr(Expr::cust(root_priority), Order::Asc)
        .order_by_expr(Expr::cust(root_due_is_null), Order::Asc)
        .order_by_expr(Expr::cust(root_due_at), Order::Asc)
        .order_by_expr(Expr::cust("(tasks.parent_task_id IS NOT NULL)"), Order::Asc)
        .order_by(tasks::Column::TaskNumber, Order::Asc)
        .order_by(tasks::Column::Id, Order::Asc);
}

/// 父子聚合排序(先筛选后聚合:WHERE 不动,只改 ORDER)。
/// 组间按根任务的 `root_column` 倒序——根=COALESCE(parent_task_id, id) 那行,相关子查询取它的值,
/// 不用自连接,既有 JOIN/筛选不受影响;组内父任务居首,子任务按 task_number。
/// 注意 offset/limit 必须在传入前挂到 statement 上(from_raw_sql 之后再挂会丢)。
fn order_family_groups(statement: Select<tasks::Entity>, root_column: &str) -> SelectorRaw<SelectModel<tasks::Model>> {
    let mut query = statement.into_query();
    query
        .order_by_expr(
            Expr::cust(format!("(SELECT r.{root_column} FROM tasks r WHERE r.id = COALESCE(tasks.parent_task_id, tasks.id))")),
            Order::Desc,
        )
        .order_by_expr(Expr::cust("(tasks.parent_task_id IS NOT NULL)"), Order::Asc)
        .order_by(tasks::Column::TaskNumber, Order::Asc);
    let (sql, values) = query.build(PostgresQueryBuilder);
    tasks::Entity::find().from_raw_sql(Statement::from_sql_and_values(DatabaseBackend::Postgres, &sql, values))
}

/// 一次查询展开视图的 project_key/project_name/status_name,批量回填避免逐行查询。
async fn hydrate_project_context(db: &DatabaseConnection, views: Vec<TaskView>) -> Result<Vec<TaskListItem>, TaskError> {
    let project_ids: HashSet<Uuid> = views.iter().map(|view| view.project_id).collect();
    let status_ids: HashSet<Uuid> = views.iter().map(|view| view.status_id).collect();
    let projects: HashMap<Uuid, (String, String)> = if project_ids.is_empty() {
        HashMap::new()
    } else {
        projects::Entity::find()
            .filter(projects::Column::Id.is_in(project_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|project| (project.id, (project.project_key, project.name)))
            .collect()
    };
    let statuses: HashMap<Uuid, (String, String)> = if status_ids.is_empty() {
        HashMap::new()
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|status| (status.id, (status.name, status.category)))
            .collect()
    };
    Ok(views
        .into_iter()
        .map(|view| {
            let (project_key, project_name) = projects.get(&view.project_id).cloned().unwrap_or_default();
            let (status_name, status_category) = statuses.get(&view.status_id).cloned().unwrap_or_default();
            TaskListItem {
                task: view,
                project_key,
                project_name,
                status_name,
                status_category,
            }
        })
        .collect())
}

pub async fn list_project_tasks(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, query: &ListTasksQuery) -> Result<TaskListResponse, TaskError> {
    let project = find_project(db, project_key).await?;
    require_read_role(db, current_user, project.id).await?;
    let statement = build_task_statement(db, &project, query).await?;
    let (page, page_size) = query.normalized();
    let total = statement.clone().count(db).await?;
    // 组间按根任务创建时间倒序(新的家庭组在前)
    let models = order_family_groups(statement.offset((page - 1) * page_size).limit(page_size + 1), "created_at").all(db).await?;
    let has_more = models.len() > page_size as usize;
    let models = models.into_iter().take(page_size as usize).collect::<Vec<_>>();
    let mut items: Vec<TaskView> = models.into_iter().map(TaskView::from).collect();
    hydrate_views(db, &mut items).await?;
    Ok(TaskListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 项目内任务查询语句组装:列表分页与 CSV 导出共用同一套过滤维度。
async fn build_task_statement(db: &DatabaseConnection, project: &projects::Model, query: &ListTasksQuery) -> Result<Select<tasks::Entity>, TaskError> {
    let mut statement = tasks::Entity::find().filter(tasks::Column::ProjectId.eq(project.id)).filter(tasks::Column::DeletedAt.is_null());
    if let Some(status_id) = query.status_id {
        statement = statement.filter(tasks::Column::StatusId.eq(status_id));
    }
    if let Some(parent_task_id) = query.parent_task_id {
        statement = statement.filter(tasks::Column::ParentTaskId.eq(parent_task_id));
    }
    if let Some(task_type) = query.task_type.as_deref() {
        let task_type = normalize_task_type(Some(task_type.to_owned()))?;
        statement = statement.filter(tasks::Column::TaskType.eq(task_type));
    }
    if let Some(keyword) = query.keyword() {
        let pattern = format!("%{}%", escape_like(&keyword));
        statement = statement.filter(Condition::any().add(tasks::Column::Title.ilike(&pattern)).add(tasks::Column::TaskKey.ilike(&pattern)));
    }
    if let Some(assignee_id) = query.assignee_id {
        statement = statement.filter(tasks::Column::AssigneeId.eq(assignee_id));
    }
    if query.unassigned == Some(true) {
        statement = statement.filter(tasks::Column::AssigneeId.is_null());
    }
    if let Some(priority) = query.priority.as_deref() {
        let priority = normalize_priority(Some(priority.to_owned()))?;
        statement = statement.filter(tasks::Column::Priority.eq(priority));
    }
    if let Some(milestone_id) = query.milestone_id {
        statement = statement.filter(tasks::Column::MilestoneId.eq(milestone_id));
    }
    if let Some(period_id) = query.period_id {
        // 多对多关联用 EXISTS,避免 join 展开导致任务行重复。
        // ExprTrait 的 eq 是 blanket impl,导入会与 std 的 max/eq 撞名,这里全限定调用。
        let sub = sea_orm::sea_query::Query::select()
            .expr(Expr::val(1))
            .from(task_periods::Entity)
            .and_where(sea_orm::sea_query::ExprTrait::eq(
                Expr::col((task_periods::Entity, task_periods::Column::TaskId)),
                Expr::col((tasks::Entity, tasks::Column::Id)),
            ))
            .and_where(sea_orm::sea_query::ExprTrait::eq(
                Expr::col((task_periods::Entity, task_periods::Column::PeriodId)),
                Expr::val(period_id),
            ))
            .to_owned();
        statement = statement.filter(Expr::exists(sub));
    }
    if let Some(label_id) = query.label_id {
        statement = statement
            .join(
                sea_orm::sea_query::JoinType::InnerJoin,
                task_labels::Entity::belongs_to(tasks::Entity).from(task_labels::Column::TaskId).to(tasks::Column::Id).into(),
            )
            .filter(task_labels::Column::LabelId.eq(label_id));
    }
    if query.overdue == Some(true) {
        statement = apply_overdue_filter(db, statement, project.id).await?;
    }
    if query.due_soon == Some(true) {
        statement = apply_due_soon_filter(db, statement, project.id).await?;
    }
    if let Some(blocked) = query.blocked {
        statement = apply_blocked_filter(statement, blocked);
    }
    Ok(statement)
}

/// 逾期过滤:截止时间已过,且状态未到完成类(项目内 done 状态集先查后排除)。
async fn apply_overdue_filter(db: &DatabaseConnection, statement: Select<tasks::Entity>, project_id: Uuid) -> Result<Select<tasks::Entity>, TaskError> {
    let done_ids = done_status_ids(db, Some(project_id)).await?;
    let statement = statement.filter(tasks::Column::DueAt.lt(Utc::now()));
    if done_ids.is_empty() {
        return Ok(statement);
    }
    Ok(statement.filter(tasks::Column::StatusId.is_not_in(done_ids)))
}

/// 逾期过滤的跨项目版本:排除所有项目的 done 类状态。
async fn apply_overdue_cross_project(db: &DatabaseConnection, statement: Select<tasks::Entity>) -> Result<Select<tasks::Entity>, TaskError> {
    let done_ids = done_status_ids(db, None).await?;
    let statement = statement.filter(tasks::Column::DueAt.lt(Utc::now()));
    if done_ids.is_empty() {
        return Ok(statement);
    }
    Ok(statement.filter(tasks::Column::StatusId.is_not_in(done_ids)))
}

/// done 类状态 id 集;project_id 为 None 时取全部项目。
async fn done_status_ids(db: &DatabaseConnection, project_id: Option<Uuid>) -> Result<Vec<Uuid>, TaskError> {
    let mut query = project_statuses::Entity::find().filter(project_statuses::Column::Category.eq("done"));
    if let Some(project_id) = project_id {
        query = query.filter(project_statuses::Column::ProjectId.eq(project_id));
    }
    Ok(query.all(db).await?.into_iter().map(|status| status.id).collect())
}

/// 7 天内到期过滤:due_at ∈ [now, now+7d] 且状态未到完成类(项目内)。
async fn apply_due_soon_filter(db: &DatabaseConnection, statement: Select<tasks::Entity>, project_id: Uuid) -> Result<Select<tasks::Entity>, TaskError> {
    let done_ids = done_status_ids(db, Some(project_id)).await?;
    let now = Utc::now();
    let until = now + chrono::TimeDelta::try_days(7).unwrap_or_default();
    let statement = statement.filter(tasks::Column::DueAt.gte(now)).filter(tasks::Column::DueAt.lte(until));
    if done_ids.is_empty() {
        return Ok(statement);
    }
    Ok(statement.filter(tasks::Column::StatusId.is_not_in(done_ids)))
}

/// 7 天内到期过滤的跨项目版本:排除所有项目的 done 类状态。
async fn apply_due_soon_cross_project(db: &DatabaseConnection, statement: Select<tasks::Entity>) -> Result<Select<tasks::Entity>, TaskError> {
    let done_ids = done_status_ids(db, None).await?;
    let now = Utc::now();
    let until = now + chrono::TimeDelta::try_days(7).unwrap_or_default();
    let statement = statement.filter(tasks::Column::DueAt.gte(now)).filter(tasks::Column::DueAt.lte(until));
    if done_ids.is_empty() {
        return Ok(statement);
    }
    Ok(statement.filter(tasks::Column::StatusId.is_not_in(done_ids)))
}

/// 阻塞过滤:true=仅看被阻塞(存在未完成前置的边),false=仅看可推进(无未完成前置的边)。
/// 「未完成」对齐 list_project_dependencies 的 is_done 语义:状态 category='done' 才算完成;已软删 blocker 的边不计。
/// 子查询需自关联 tasks(blocker 行),故 blocker 记为 bt、其状态行记为 bs;category 全局有效,项目内/跨项目共用此实现。
fn apply_blocked_filter(statement: Select<tasks::Entity>, blocked: bool) -> Select<tasks::Entity> {
    use sea_orm::sea_query::{Alias, ExprTrait, JoinType, Query};
    let blocker = Alias::new("bt");
    let blocker_status = Alias::new("bs");
    let sub = Query::select()
        .expr(Expr::val(1))
        .from(task_dependencies::Entity)
        .join_as(
            JoinType::InnerJoin,
            tasks::Entity,
            blocker.clone(),
            ExprTrait::eq(
                Expr::col((blocker.clone(), tasks::Column::Id)),
                Expr::col((task_dependencies::Entity, task_dependencies::Column::DependsOnTaskId)),
            ),
        )
        .join_as(
            JoinType::InnerJoin,
            project_statuses::Entity,
            blocker_status.clone(),
            ExprTrait::eq(Expr::col((blocker_status.clone(), project_statuses::Column::Id)), Expr::col((blocker.clone(), tasks::Column::StatusId))),
        )
        // 关联外层任务行;ExprTrait 全限定调用,与 std 方法撞名的处理对齐上方 period 筛选。
        .and_where(ExprTrait::eq(
            Expr::col((task_dependencies::Entity, task_dependencies::Column::TaskId)),
            Expr::col((tasks::Entity, tasks::Column::Id)),
        ))
        .and_where(ExprTrait::is_null(Expr::col((blocker, tasks::Column::DeletedAt))))
        .and_where(ExprTrait::ne(Expr::col((blocker_status, project_statuses::Column::Category)), "done"))
        .to_owned();
    if blocked {
        statement.filter(Expr::exists(sub))
    } else {
        statement.filter(Condition::all().not().add(Expr::exists(sub)))
    }
}

/// LIKE 模式转义:百分号、下划线与反斜杠按字面匹配。
fn escape_like(value: &str) -> String {
    value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

pub async fn detail(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<TaskView, TaskError> {
    let task = find_task(db, task_key, false).await?;
    require_read_role(db, current_user, task.project_id).await?;
    let mut view = TaskView::from(task);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    Ok(view)
}

pub async fn create_project_task(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, mut request: CreateTaskRequest) -> Result<TaskView, TaskError> {
    let project = find_project(db, project_key).await?;
    ensure_project_open(&project)?;
    let role = require_write_role(db, current_user, project.id, "create", None).await?;
    request.parent_task_id = None;
    create_task(db, current_user, project, role, request).await
}

pub async fn create_subtask(db: &DatabaseConnection, current_user: &CurrentUser, parent_task_key: &str, mut request: CreateTaskRequest) -> Result<TaskView, TaskError> {
    let parent = find_task(db, parent_task_key, false).await?;
    let role = require_write_role(db, current_user, parent.project_id, "create", None).await?;
    request.parent_task_id = Some(parent.id);
    let project = projects::Entity::find_by_id(parent.project_id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TaskError::NotFound)?;
    ensure_project_open(&project)?;
    create_task(db, current_user, project, role, request).await
}

/// 建任务时的评审人默认值：指派给别人（负责人不是创建者）又没填评审人 ⇒ 创建者当验收人，
/// 即「谁拆解、谁验收」。负责人是自己不设（自己审自己无意义），没定负责人也不设（谁做还不知道）。
///
/// 主任务、子任务、阶段链共用这一条 —— 各自实现会分叉：此前只有 `create_subtask` 补，
/// 主任务漏了没人补，指派给别人又忘了填评审人的任务会一路走到「评审中」才被
/// `ensure_reviewer_before_review` 拦下，那时任务已建完、通知已发给负责人。
fn default_reviewer_id(creator_id: Uuid, assignee_id: Option<Uuid>, reviewer_id: Option<Uuid>) -> Option<Uuid> {
    match (reviewer_id, assignee_id) {
        (Some(reviewer), _) => Some(reviewer),
        (None, Some(assignee)) if assignee != creator_id => Some(creator_id),
        _ => None,
    }
}

async fn create_task(db: &DatabaseConnection, current_user: &CurrentUser, project: projects::Model, role: EffectiveProjectRole, mut request: CreateTaskRequest) -> Result<TaskView, TaskError> {
    let title = required_title(request.title)?;
    let priority = normalize_priority(request.priority)?;
    let task_type = normalize_task_type(request.task_type)?;
    validate_task_schedule(request.start_at, request.due_at)?;
    request.reviewer_id = default_reviewer_id(current_user.user_id, request.assignee_id, request.reviewer_id);
    if let Some(assignee_id) = request.assignee_id {
        validate_task_user(db, project.id, assignee_id, "负责人").await?;
    }
    if let Some(reviewer_id) = request.reviewer_id {
        validate_task_user(db, project.id, reviewer_id, "评审人").await?;
    }
    let txn = db.begin().await?;

    // 幂等（docs/21 第 3 层）：同一发起方重试 / 重放时，同一 client_request_id 只落一条。
    // ⚠️ 它拦的是「同一个发起方」的重试（前端双击、超时重发、Agent 重跑同一步）——
    // key 由发起方自己持有；两个**不同**发起方不会生成同一个 key，那不属于幂等范畴。
    // 并发窗口（两个请求同时通过预查）由唯一索引 tasks_client_request_id_key 兜底，见下方 insert。
    if let Some(client_request_id) = request.client_request_id.as_deref()
        && let Some(existing) = tasks::Entity::find()
            .filter(tasks::Column::ProjectId.eq(project.id))
            .filter(tasks::Column::ClientRequestId.eq(client_request_id))
            .filter(tasks::Column::DeletedAt.is_null())
            .one(&txn)
            .await?
    {
        return Err(TaskError::Conflict(format!("相同 client_request_id 已存在：{}", existing.task_key)));
    }

    let parent = if let Some(parent_id) = request.parent_task_id {
        let parent = tasks::Entity::find_by_id(parent_id)
            .filter(tasks::Column::ProjectId.eq(project.id))
            .filter(tasks::Column::DeletedAt.is_null())
            .one(&txn)
            .await?
            .ok_or(TaskError::NotFound)?;
        task_rules::classify_new_task(NewTaskParent {
            parent_task_id: Some(parent.id),
            parent_already_has_parent: parent.parent_task_id.is_some(),
        })
        .map_err(|error| TaskError::Conflict(error.to_string()))?;
        Some(parent)
    } else {
        task_rules::classify_new_task(NewTaskParent {
            parent_task_id: None,
            parent_already_has_parent: false,
        })
        .map_err(|error| TaskError::Conflict(error.to_string()))?;
        None
    };

    let status = find_status_for_create(&txn, project.id, request.status_id).await?;

    // 创建即落在「评审中」列同样必须指定评审人（与流转门槛一致），防止任务一出生就卡评审无人接单。
    // 指派给别人的情况上面已经补过评审人，走到这里的只剩「没定负责人」「负责人是自己」两种。
    if status.category == "review" && request.reviewer_id.is_none() {
        return Err(TaskError::ForbiddenAction("创建在「评审中」状态的任务必须指定评审人".to_owned()));
    }

    // 初始状态校验统一走流转规则表: from=None(从无到有), to=目标 category。
    // 根任务: task_relation=None(创建时还没有 assignee/reviewer 关系), 默认规则下仅 manager 可建。
    // 子任务: 关系维度取父任务视角 —— 父任务的 assignee/reviewer 可在其下拆子任务
    // (默认规则 reviewer/assignee allow), 与父任务无关的成员仍被兜底 block 拦截。
    // 命中 block(含存量 require_approval) → 拒绝创建; 拒绝统一留痕。
    let create_relation = parent.as_ref().and_then(|p| determine_task_relation(p, current_user.user_id));
    gate_transition_rule(
        &RuleGateCtx {
            db,
            actor: current_user,
            action: "create",
            project_id: project.id,
            task_id: None,
        },
        resolve_transition_rule(db, project.id, None, &status.category, role.to_str(), create_relation).await,
        |rule| {
            format!(
                "项目不允许创建「{}」类状态的任务（规则优先级 {}），换个初始状态或联系管理员。",
                status.category, rule.priority
            )
        },
    )
    .await?;
    if let Some(milestone_id) = request.milestone_id {
        validate_milestone(&txn, project.id, milestone_id).await?;
    }
    // 子任务周期完全跟随主任务:无条件镜像父任务集合(含顺延标记,忽略请求值)。
    // 一级任务的空 period_ids 是**合法的待办池状态**,不再因为项目开了周期就 400
    // (2026-11-24 产品口径:允许无周期;MCP 工具反复漏填正是这条隐式硬规则逼出来的)。
    let parent_period_links: Vec<task_periods::Model> = if let Some(parent) = parent.as_ref() {
        task_periods::Entity::find().filter(task_periods::Column::TaskId.eq(parent.id)).all(&txn).await?
    } else {
        Vec::new()
    };
    let is_subtask = parent.is_some();
    let parent_deferred: HashMap<Uuid, Option<DateTime<Utc>>> = parent_period_links.iter().map(|link| (link.period_id, link.deferred_at)).collect();
    let period_ids = if is_subtask { parent_deferred.keys().copied().collect() } else { request.period_ids.clone() };
    let existing_for_validate: HashSet<Uuid> = parent_deferred.keys().copied().collect();
    validate_period_ids(&txn, project.id, &existing_for_validate, &period_ids).await?;
    if let Some(hours) = request.estimated_hours {
        validate_estimated_hours(hours)?;
    }
    let task_number = next_task_number(&txn, project.id).await?;
    // 新任务追加到目标列末尾,保证列内 position 连续。
    let position = next_position_in_column(&txn, project.id, status.id).await?;
    let now = Utc::now();
    // 建成完成列的 bug 等于当场关闭一个缺陷，必须有结论；创建接口不收结论，
    // 所以这种情况直接拒，不拿默认值代填（否则「已修」变成无需表态的默认结果）。
    if status.category == "done" && task_type == "bug" {
        return Err(TaskError::InvalidInput(
            "缺陷不能直接建到完成列，先建到未完成状态，关闭时给结论。".to_owned(),
        ));
    }
    let initial_resolution: Option<String> = None;
    let task = tasks::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_key: Set(format!("{}-{}", project.project_key, task_number)),
        project_id: Set(project.id),
        parent_task_id: Set(parent.map(|value| value.id)),
        client_request_id: Set(request.client_request_id),
        status_id: Set(status.id),
        position: Set(position),
        milestone_id: Set(request.milestone_id),
        title: Set(title),
        description: Set(request.description),
        priority: Set(priority),
        task_type: Set(task_type),
        resolution: Set(initial_resolution),
        reporter_id: Set(current_user.user_id),
        assignee_id: Set(request.assignee_id),
        reviewer_id: Set(request.reviewer_id),
        start_at: Set(request.start_at),
        due_at: Set(request.due_at),
        estimated_hours: Set(request.estimated_hours),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
        task_number: Set(task_number),
    }
    .insert(&txn)
    .await
    .map_err(|error| {
        // 并发窗口兜底：唯一索引 tasks_client_request_id_key 撞车 ⇒ 转成 409 而不是 500。
        if is_client_request_id_conflict(&error) {
            TaskError::Conflict("相同 client_request_id 已存在（并发创建），请改用已建任务".to_owned())
        } else {
            TaskError::Database(error)
        }
    })?;
    if !period_ids.is_empty() {
        let rows: Vec<task_periods::ActiveModel> = period_ids
            .iter()
            .map(|period_id| task_periods::ActiveModel {
                task_id: Set(task.id),
                period_id: Set(*period_id),
                created_at: Set(now),
                // 子任务镜像父任务足迹:沿用父关联行上的顺延标记。
                deferred_at: Set(if is_subtask { parent_deferred.get(period_id).copied().flatten() } else { None }),
            })
            .collect();
        task_periods::Entity::insert_many(rows).exec(&txn).await?;
    }
    // 分配/评审通知与任务写入同事务,失败即整体回滚。
    let actor_name = actor_display_name(db, current_user.user_id).await?;
    if let Some(assignee_id) = task.assignee_id {
        notify_task_event(&txn, &[assignee_id], current_user, &actor_name, &task, &project.project_key, notification_service::KIND_ASSIGNED).await?;
    }
    if let Some(reviewer_id) = task.reviewer_id {
        notify_task_event(
            &txn,
            &[reviewer_id],
            current_user,
            &actor_name,
            &task,
            &project.project_key,
            notification_service::KIND_REVIEW_REQUESTED,
        )
        .await?;
    }
    // task.created: webhook-only,无站内通知收件人(创建者自知;assignee/reviewer 已收到专属通知)。
    {
        let _ = notification_service::notify(
            &txn,
            &[],
            current_user,
            &actor_name,
            &task,
            &project.project_key,
            notification_service::KIND_CREATED,
            format!("{actor_name} 创建了 {}「{}」", task.task_key, task.title),
        )
        .await;
    }
    write_task_log(
        &txn,
        current_user,
        &task,
        "create",
        format!("创建任务 {}", task.task_key),
        json!({ "task_key": task.task_key, "status_id": task.status_id, "parent_task_id": task.parent_task_id, "milestone_id": task.milestone_id, "period_ids": period_ids }),
        Some(serde_json::to_value(&task)?),
        serde_json::to_value(&task).ok(),
    )
    .await?;
    txn.commit().await?;
    let mut view = TaskView::from(task);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    Ok(view)
}

/// 「改了就要通知」的字段白名单（`diff` 的 key → 中文名）。
/// ⚠️ **结构性**字段（`period_ids` / `parent_task_id` / 标签）**故意不在内** —— 它们要么是
/// 内部编排（周期集合随父任务联动），要么噪声大于价值；`assignee_id` / `reviewer_id` 也不在，
/// 那两个走各自的专门通知（指派 / 待评审 / 改派）。
const NOTIFY_ON_UPDATE_FIELDS: &[(&str, &str)] = &[
    ("title", "标题"),
    ("description", "描述"),
    ("priority", "优先级"),
    ("task_type", "类型"),
    ("start_at", "开始日期"),
    ("due_at", "截止日期"),
    ("milestone_id", "里程碑"),
    ("estimated_hours", "预估工时"),
    ("resolution", "关闭结论"),
];

pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: UpdateTaskRequest) -> Result<TaskView, TaskError> {
    update_inner(db, current_user, task_key, request, false).await
}

/// `bypass_approval=true` 仅供 L2 审批单「批准后重放」使用 —— 重放会再走一遍本函数，
/// 若不显式绕过审批闸，同一份高危变更会再挂一张审批单（自循环）。
pub(super) async fn update_inner(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: UpdateTaskRequest, bypass_approval: bool) -> Result<TaskView, TaskError> {
    let task = find_task(db, task_key, false).await?;
    let role = require_write_role(db, current_user, task.project_id, "update", Some(task.id)).await?;
    ensure_project_open_by_id(db, task.project_id).await?;
    // 子任务周期跟随主任务,不接受在子任务上直接调整周期集合。
    if task.parent_task_id.is_some() && request.period_ids.is_some() {
        return Err(TaskError::InvalidInput("子任务周期跟随主任务，请在主任务上调整".to_owned()));
    }
    let old = serde_json::to_value(&task)?;
    // L2 审批闸要存原始请求载荷（批准时反序列化重放）；只有可能触发闸才序列化。
    let approval_payload = if current_user.api_key_require_approval && !bypass_approval {
        Some(serde_json::to_value(&request)?)
    } else {
        None
    };
    let next_start_at = request.start_at.unwrap_or(task.start_at);
    let next_due_at = request.due_at.unwrap_or(task.due_at);
    validate_task_schedule(next_start_at, next_due_at)?;
    let mut active: tasks::ActiveModel = task.clone().into_active_model();
    let mut diff = serde_json::Map::new();
    if let Some(title) = request.title {
        active.title = Set(required_title(title)?);
        diff.insert("title".to_owned(), json!(active.title.as_ref()));
    }
    if let Some(description) = request.description {
        active.description = Set(description.clone());
        diff.insert("description".to_owned(), json!(description));
    }
    if let Some(priority) = request.priority {
        let priority = normalize_priority(Some(priority))?;
        active.priority = Set(priority.clone());
        diff.insert("priority".to_owned(), json!(priority));
    }
    if let Some(task_type) = request.task_type {
        let task_type = normalize_task_type(Some(task_type))?;
        active.task_type = Set(task_type.clone());
        diff.insert("task_type".to_owned(), json!(task_type));
    }
    // 关闭结论（与状态正交）：完成列内可改（修正误判）；显式 null 拒绝——
    // 清空由「离开完成列」自动完成（见 transition/move_task 的 leaves_done）。
    if let Some(resolution) = request.resolution {
        let value = resolution.ok_or_else(|| TaskError::InvalidInput("关闭结论不能手动清空，任务离开完成列时自动清除".to_owned()))?;
        let value = validate_resolution(value)?;
        if active.task_type.as_ref().as_str() != "bug" {
            return Err(TaskError::InvalidInput("关闭结论仅适用于 bug 任务".to_owned()));
        }
        let current_status = project_statuses::Entity::find_by_id(task.status_id)
            .one(db)
            .await?
            .ok_or_else(|| TaskError::InvalidInput("原状态不存在".to_owned()))?;
        if current_status.category != "done" {
            return Err(TaskError::InvalidInput("任务位于完成列时才能设置关闭结论".to_owned()));
        }
        active.resolution = Set(Some(value.clone()));
        diff.insert("resolution".to_owned(), json!(value));
    }
    // 类型从 bug 改走且关闭结论非空 → 自动清除（不变式：resolution 非空 ⇒ task_type='bug'）。
    if active.task_type.as_ref().as_str() != "bug" && task.resolution.is_some() && !diff.contains_key("resolution") {
        active.resolution = Set(None);
        diff.insert("resolution".to_owned(), json!(Option::<String>::None));
    }
    if let Some(assignee_id) = request.assignee_id {
        if let Some(assignee_id) = assignee_id {
            validate_task_user(db, task.project_id, assignee_id, "负责人").await?;
        }
        active.assignee_id = Set(assignee_id);
        diff.insert("assignee_id".to_owned(), json!(assignee_id));
    }
    if let Some(reviewer_id) = request.reviewer_id {
        if let Some(reviewer_id) = reviewer_id {
            validate_task_user(db, task.project_id, reviewer_id, "评审人").await?;
        }
        active.reviewer_id = Set(reviewer_id);
        diff.insert("reviewer_id".to_owned(), json!(reviewer_id));
    }
    if let Some(start_at) = request.start_at {
        active.start_at = Set(start_at);
        diff.insert("start_at".to_owned(), json!(start_at));
    }
    if let Some(due_at) = request.due_at {
        active.due_at = Set(due_at);
        diff.insert("due_at".to_owned(), json!(due_at));
    }
    if let Some(estimated_hours) = request.estimated_hours {
        if let Some(hours) = estimated_hours {
            validate_estimated_hours(hours)?;
        }
        active.estimated_hours = Set(estimated_hours);
        diff.insert("estimated_hours".to_owned(), json!(estimated_hours));
    }
    let mut new_parent_period_links: Option<Vec<task_periods::Model>> = None;
    if let Some(parent_task_id) = request.parent_task_id {
        let next_parent = match parent_task_id {
            Some(parent_id) => {
                if parent_id == task.id {
                    return Err(TaskError::InvalidInput("任务不能挂靠到自己".to_owned()));
                }
                let parent = tasks::Entity::find_by_id(parent_id)
                    .filter(tasks::Column::ProjectId.eq(task.project_id))
                    .filter(tasks::Column::DeletedAt.is_null())
                    .one(db)
                    .await?
                    .ok_or(TaskError::InvalidInput("父任务不存在或不属于当前项目".to_owned()))?;
                // 复用两层规则:目标父任务自身必须是根任务,保证 任务→子任务 两层结构。
                task_rules::classify_new_task(NewTaskParent {
                    parent_task_id: Some(parent.id),
                    parent_already_has_parent: parent.parent_task_id.is_some(),
                })
                .map_err(|error| TaskError::Conflict(error.to_string()))?;
                Some(parent.id)
            }
            None => None,
        };
        if next_parent != task.parent_task_id {
            if let Some(parent_id) = next_parent {
                // 挂靠新父任务时,周期集合以父集合(含顺延标记)为准(事务内同步覆盖)。
                new_parent_period_links = Some(task_periods::Entity::find().filter(task_periods::Column::TaskId.eq(parent_id)).all(db).await?);
            }
            active.parent_task_id = Set(next_parent);
            diff.insert("parent_task_id".to_owned(), json!(next_parent));
        }
    }
    if let Some(milestone_id) = request.milestone_id {
        if let Some(milestone_id) = milestone_id {
            validate_milestone(db, task.project_id, milestone_id).await?;
        }
        active.milestone_id = Set(milestone_id);
        diff.insert("milestone_id".to_owned(), json!(milestone_id));
    }
    // 周期关联整组替换:只在实际变化时进入更新路径。
    let mut next_period_ids: Option<Vec<Uuid>> = None;
    if let Some(period_ids) = &request.period_ids {
        let existing: HashSet<Uuid> = task_periods::Entity::find()
            .filter(task_periods::Column::TaskId.eq(task.id))
            .all(db)
            .await?
            .into_iter()
            .map(|link| link.period_id)
            .collect();
        validate_period_ids(db, task.project_id, &existing, period_ids).await?;
        let target: HashSet<Uuid> = period_ids.iter().cloned().collect();
        if target != existing {
            next_period_ids = Some(period_ids.clone());
            diff.insert("period_ids".to_owned(), json!(period_ids));
        }
    }
    // 周期集合落库值:挂靠新父任务时以父集合(含顺延标记)为准,覆盖请求值(子任务跟随主任务)。
    let next_period_links: Option<HashMap<Uuid, Option<DateTime<Utc>>>> = new_parent_period_links.as_ref().map(|links| links.iter().map(|link| (link.period_id, link.deferred_at)).collect());
    if new_parent_period_links.is_some() {
        let ids: Vec<Uuid> = next_period_links.as_ref().map(|target| target.keys().copied().collect()).unwrap_or_default();
        diff.insert("period_ids".to_owned(), json!(ids));
    }
    if diff.is_empty() {
        let mut view = TaskView::from(task);
        hydrate_user_names(db, std::slice::from_mut(&mut view)).await?;
        return Ok(view);
    }
    // L2 高危变更审批闸：仅「开了审批开关的 API Key」且本次 diff 命中高危字段时触发 ——
    // 不落库，挂 pending_change 审批单。web 会话 api_key_require_approval 恒 false，不经过。
    if let Some(payload) = approval_payload
        && diff.keys().any(|k| super::pending_change::HIGH_RISK_APPROVAL_FIELDS.contains(&k.as_str()))
    {
        let old_json = old_with_period_ids(db, task.id, &diff, &old).await?;
        return super::pending_change::submit(db, current_user, &task, payload, diff, old_json).await;
    }
    // L1 变更回执：MCP/OpenAPI 调用附「旧值 → 新值」可读明细，Agent 原样转告发起人
    // (变更快照确认);web 端人在界面上直接看到结果，不附带。period_ids 不是 tasks 表列,
    // old 快照里缺这项，单独补查改前周期集合。
    let receipt_ctx = if matches!(current_user.request_source, RequestSource::Mcp | RequestSource::OpenApi) {
        let old_json = old_with_period_ids(db, task.id, &diff, &old).await?;
        Some((diff.clone(), old_json))
    } else {
        None
    };
    active.updated_at = Set(Utc::now());
    let txn = db.begin().await?;
    // 乐观锁：请求基于旧版本时拒绝覆盖（docs/21 第 4 层）。
    optimistic_lock::lock_and_check(&txn, tasks::Entity::find_by_id(task.id), request.expected_updated_at)
        .await
        .map_err(map_lock_error)?;
    let updated = active.update(&txn).await?;
    let now = Utc::now();
    if let Some(target) = &next_period_links {
        apply_task_periods(&txn, task.id, target, now).await?;
    } else if let Some(period_ids) = &next_period_ids {
        set_task_periods(&txn, task.id, period_ids, now).await?;
    }
    // 根任务的周期集合变更级联到所有未删除子任务,镜像主任务足迹(含顺延标记)。
    if task.parent_task_id.is_none() && (next_period_links.is_some() || next_period_ids.is_some()) {
        cascade_task_periods(&txn, task.id, now).await?;
    }
    // 换了负责人/评审人才通知,清空与不变都不打扰。
    let actor_name = actor_display_name(db, current_user.user_id).await?;
    let project = projects::Entity::find_by_id(task.project_id).one(db).await?.ok_or(TaskError::NotFound)?;
    if let Some(new_assignee) = updated.assignee_id
        && Some(new_assignee) != task.assignee_id
    {
        notify_task_event(&txn, &[new_assignee], current_user, &actor_name, &updated, &project.project_key, notification_service::KIND_ASSIGNED).await?;
    }
    if let Some(new_reviewer) = updated.reviewer_id
        && Some(new_reviewer) != task.reviewer_id
    {
        notify_task_event(
            &txn,
            &[new_reviewer],
            current_user,
            &actor_name,
            &updated,
            &project.project_key,
            notification_service::KIND_REVIEW_REQUESTED,
        )
        .await?;
    }
    // ① 改了「内容字段」⇒ 通知负责人 / 创建人 / 评审人（2026-10-11 补；此前只有审计日志，
    //    别人把你任务的截止日期改了，你完全不知道）。
    let changed_labels: Vec<&str> = NOTIFY_ON_UPDATE_FIELDS.iter().filter(|(key, _)| diff.contains_key(*key)).map(|(_, label)| *label).collect();
    if !changed_labels.is_empty() {
        let summary = format!("{actor_name} 改了 {}「{}」的 {}", updated.task_key, updated.title, changed_labels.join("、"));
        notification_service::notify(
            &txn,
            &notification_service::task_audience(&updated),
            current_user,
            &actor_name,
            &updated,
            &project.project_key,
            notification_service::KIND_UPDATED,
            summary,
        )
        .await?;
    }
    // ② 改派：**原负责人**也要知道「这任务不再归我了」（新负责人已由上面的 KIND_ASSIGNED 通知）。
    if let Some(old_assignee) = task.assignee_id
        && Some(old_assignee) != updated.assignee_id
    {
        let summary = match updated.assignee_id {
            Some(new_id) => {
                let new_name = notification_service::display_name_of(db, new_id).await.unwrap_or_else(|_| "其他人".to_owned());
                format!("{actor_name} 把 {}「{}」改派给了 {new_name}", updated.task_key, updated.title)
            }
            None => format!("{actor_name} 取消了你在 {}「{}」的负责人", updated.task_key, updated.title),
        };
        notification_service::notify(
            &txn,
            &[old_assignee],
            current_user,
            &actor_name,
            &updated,
            &project.project_key,
            notification_service::KIND_UPDATED,
            summary,
        )
        .await?;
    }
    // docs/21 D6：非负责人改派负责人 → 额外越界留痕（Manager+ 与评审人豁免，不阻断）。
    let override_assignee = diff.contains_key("assignee_id") && is_out_of_scope_override(role, &task, current_user.user_id);
    write_task_log(
        &txn,
        current_user,
        &updated,
        "update",
        format!("更新任务 {}", updated.task_key),
        serde_json::Value::Object(diff),
        Some(old),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    if override_assignee {
        write_override_log(&txn, current_user, &updated, "assignee", json!({ "assignee_id": updated.assignee_id, "actor_role": role.to_str() })).await?;
    }
    txn.commit().await?;
    let mut view = TaskView::from(updated);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    if let Some((receipt_diff, receipt_old)) = receipt_ctx {
        view.change_receipt = Some(crate::modules::audit::service::build_change_receipt(db, &receipt_diff, &receipt_old).await?);
    }
    Ok(view)
}

pub async fn transition(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: TransitionTaskRequest) -> Result<TaskView, TaskError> {
    let task = find_task(db, task_key, false).await?;
    let role = require_write_role(db, current_user, task.project_id, "transition", Some(task.id)).await?;
    ensure_project_open_by_id(db, task.project_id).await?;
    let status = project_statuses::Entity::find_by_id(request.status_id)
        .filter(project_statuses::Column::ProjectId.eq(task.project_id))
        .one(db)
        .await?
        .ok_or_else(|| TaskError::InvalidInput("目标状态不属于当前项目".to_owned()))?;
    // 基于项目可配置的流转规则做决策 (old_status 在 resolve 里一并查出)
    let old_status = project_statuses::Entity::find_by_id(task.status_id)
        .one(db)
        .await?
        .ok_or_else(|| TaskError::InvalidInput("原状态不存在".to_owned()))?;
    gate_transition_rule(
        &RuleGateCtx {
            db,
            actor: current_user,
            action: "transition",
            project_id: task.project_id,
            task_id: Some(task.id),
        },
        resolve_transition_rule(
            db,
            task.project_id,
            Some(&old_status.category),
            &status.category,
            role.to_str(),
            determine_task_relation(&task, current_user.user_id),
        )
        .await,
        |rule| {
            format!(
                "项目不允许从「{}」流转到「{}」（规则 #{} 优先级 {}），换个目标状态或联系管理员。",
                old_status.name, status.name, rule.priority, rule.priority
            )
        },
    )
    .await?;
    if let Some(hours) = request.actual_hours {
        validate_actual_hours(hours)?;
    }
    // 关闭结论提前校验（被拦不落任何日志，与交接单门槛同原则）：
    // 只有 bug 转入完成列时才有意义，其余携带一律拒绝而非静默忽略。
    if let Some(resolution) = &request.resolution {
        validate_resolution(resolution.clone())?;
        if task.task_type != "bug" {
            return Err(TaskError::InvalidInput("关闭结论仅适用于 bug 任务".to_owned()));
        }
        if status.category != "done" {
            return Err(TaskError::InvalidInput("只有转入完成列时才能设置关闭结论".to_owned()));
        }
    }
    if status.id == task.status_id {
        let mut view = TaskView::from(task);
        hydrate_user_names(db, std::slice::from_mut(&mut view)).await?;
        return Ok(view);
    }
    // 仅「非完成类 → 完成类」触发自动落账,完成列之间互转不重复登记。
    let enters_done = status.category == "done" && old_status.category != "done";
    // 对称的反向:「完成类 → 非完成类」= 前置回退,被它阻塞的任务该重新留意(见 notify_reblocked)。
    let leaves_done = old_status.category == "done" && status.category != "done";
    // 交接单门槛（仅主任务）：进出「评审中」必须单据填齐（漏填业务字段,被拦不写日志）。
    // 是否校验由流转规则驱动（require_handover 规则的存在性开关，见 handover_gate_required）——
    // 项目可在「设置 → 流转规则」用「交接单」开关关闭；规则引擎的 allow/block 判定不受影响。
    // 评审人门槛：进「评审中」必须已指定评审人（对所有任务生效），防止任务卡在评审无人接单。
    // 子任务门槛（仅主任务）：进「评审中」时未取消子任务必须全完工，被拦时留 blocked 日志。
    if old_status.category != "review" && status.category == "review" {
        ensure_reviewer_before_review(&task)?;
        gate_subtasks_done(db, current_user, "transition", &task, role.to_str(), determine_task_relation(&task, current_user.user_id)).await?;
        if handover_gate_required(db, task.project_id, true, role.to_str(), determine_task_relation(&task, current_user.user_id), &task.task_type).await? {
            gate_handover(db, current_user, "transition", &task, true).await?;
        }
    } else if old_status.category == "review"
        && status.category != "review"
        && handover_gate_required(db, task.project_id, false, role.to_str(), determine_task_relation(&task, current_user.user_id), &task.task_type).await?
    {
        gate_handover(db, current_user, "transition", &task, false).await?;
    }
    let txn = db.begin().await?;
    // 换列后追加到新列末尾,旧列收口补齐空档。
    let position = next_position_in_column(&txn, task.project_id, status.id).await?;
    let old_status_id = task.status_id;
    let mut active: tasks::ActiveModel = task.clone().into_active_model();
    active.status_id = Set(status.id);
    active.position = Set(position);
    apply_resolution_on_transition(&mut active, &task, &status.category, request.resolution)?;
    active.updated_at = Set(Utc::now());
    // 乐观锁：请求基于旧版本时拒绝覆盖（docs/21 第 4 层）。
    optimistic_lock::lock_and_check(&txn, tasks::Entity::find_by_id(task.id), request.expected_updated_at)
        .await
        .map_err(map_lock_error)?;
    let updated = active.update(&txn).await?;
    if enters_done {
        auto_log_completion_work(&txn, current_user, &updated, request.actual_hours, request.work_log_note.as_deref()).await?;
        // 子任务完成 → 主任务未取消子任务全部完成时，提醒负责人填交接单、推进评审（agentd 触发源）。
        if updated.parent_task_id.is_some() {
            notify_parent_ready_if_all_done(db, &txn, current_user, &updated).await?;
        }
    }
    // 出「评审中」后把本轮结论写回交接单（approved = 去了完成列）。
    if old_status.category == "review" && status.category != "review" {
        mark_reviewed_handover(&txn, &task, status.category == "done").await?;
    }
    // 里程碑达成由关联任务实时派生；这里只负责「刚好全部完成」时发一次通知，不写状态。
    if let Some(mid) = updated.milestone_id {
        let _ = super::super::milestones::service::notify_milestone_reached_on_transition(&txn, mid, current_user, &old_status.category, &status.category).await;
    }
    // 周期「建议关闭」检查: 仅「非完成 → 完成」才可能促成周期全完工,
    // 完成列互转/reopen 不触发, 避免无谓统计与重复通知。
    if enters_done {
        let active_period_ids = super::super::periods::service::active_periods_for_task(&txn, updated.id).await.unwrap_or_default();
        for pid in active_period_ids {
            let _ = super::super::periods::service::suggest_close_for_period(&txn, pid, current_user).await;
        }
    }
    // 进完成类 ⇒ 被它阻塞的任务里，「最后一个阻塞也解除了」的那些可以开工了（projecty-agent/docs/23 §7.7）
    if enters_done {
        notify_unblocked(db, &txn, current_user, &updated, UnblockCause::Completed).await?;
    }
    // 出完成类 ⇒ 反向:被它阻塞的任务重新被压上石头,通知其负责人产出依据可能变化
    if leaves_done {
        notify_reblocked(db, &txn, current_user, &updated, &status.name).await?;
    }
    compact_column(&txn, task.project_id, old_status_id).await?;
    notify_transition(db, &txn, current_user, &task, &status.name, old_status.category != "review" && status.category == "review").await?;
    write_task_log(
        &txn,
        current_user,
        &updated,
        "status_transition",
        format!("变更任务 {} 状态", updated.task_key),
        json!({ "from_status_id": task.status_id, "to_status_id": status.id }),
        Some(serde_json::to_value(&task)?),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    // docs/21 D6：非负责人改状态 → 额外越界留痕（Manager+ 与评审人豁免，不阻断）。
    if is_out_of_scope_override(role, &task, current_user.user_id) {
        write_override_log(
            &txn,
            current_user,
            &updated,
            "status",
            json!({ "from_status_id": task.status_id, "to_status_id": status.id, "actor_role": role.to_str() }),
        )
        .await?;
    }
    txn.commit().await?;
    let mut view = TaskView::from(updated);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    Ok(view)
}

/// 看板拖拽落点:换列与列内重排共用,目标列按给定下标插入并整体重编号。
pub async fn move_task(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: MoveTaskRequest) -> Result<TaskView, TaskError> {
    let task = find_task(db, task_key, false).await?;
    let role = require_write_role(db, current_user, task.project_id, "move", Some(task.id)).await?;
    ensure_project_open_by_id(db, task.project_id).await?;
    let status = project_statuses::Entity::find_by_id(request.status_id)
        .filter(project_statuses::Column::ProjectId.eq(task.project_id))
        .one(db)
        .await?
        .ok_or_else(|| TaskError::InvalidInput("目标状态不属于当前项目".to_owned()))?;
    // 跨列才算状态流转,同列仅重排维持既有写权限语义。
    let old_status = project_statuses::Entity::find_by_id(task.status_id)
        .one(db)
        .await?
        .ok_or_else(|| TaskError::InvalidInput("原状态不存在".to_owned()))?;
    if status.id != task.status_id {
        gate_transition_rule(
            &RuleGateCtx {
                db,
                actor: current_user,
                action: "move",
                project_id: task.project_id,
                task_id: Some(task.id),
            },
            resolve_transition_rule(
                db,
                task.project_id,
                Some(&old_status.category),
                &status.category,
                role.to_str(),
                determine_task_relation(&task, current_user.user_id),
            )
            .await,
            |rule| {
                format!(
                    "项目不允许从「{}」流转到「{}」（优先级 {}），换个目标状态或联系管理员。",
                    old_status.name, status.name, rule.priority
                )
            },
        )
        .await?;
    }
    if let Some(hours) = request.actual_hours {
        validate_actual_hours(hours)?;
    }
    // 关闭结论提前校验：同 transition（被拦不落任何日志）。
    if let Some(resolution) = &request.resolution {
        validate_resolution(resolution.clone())?;
        if task.task_type != "bug" {
            return Err(TaskError::InvalidInput("关闭结论仅适用于 bug 任务".to_owned()));
        }
        if status.category != "done" {
            return Err(TaskError::InvalidInput("只有转入完成列时才能设置关闭结论".to_owned()));
        }
    }
    // 仅「非完成类 → 完成类」触发自动落账,完成列之间互转不重复登记。
    let enters_done = status.id != task.status_id && status.category == "done" && old_status.category != "done";
    // 对称的反向:「完成类 → 非完成类」= 前置回退(见 transition 里同名判定与 notify_reblocked)。
    let leaves_done = status.id != task.status_id && old_status.category == "done" && status.category != "done";
    // 交接单门槛（仅主任务）：跨列进出「评审中」必须单据填齐（漏填业务字段,被拦不写日志）。
    // 是否校验由流转规则驱动（require_handover 规则的存在性开关，见 handover_gate_required）。
    // 评审人门槛：进「评审中」必须已指定评审人（对所有任务生效），防止任务卡在评审无人接单。
    // 子任务门槛（仅主任务）：进「评审中」时未取消子任务必须全完工，被拦时留 blocked 日志。
    if status.id != task.status_id {
        if old_status.category != "review" && status.category == "review" {
            ensure_reviewer_before_review(&task)?;
            gate_subtasks_done(db, current_user, "move", &task, role.to_str(), determine_task_relation(&task, current_user.user_id)).await?;
            if handover_gate_required(db, task.project_id, true, role.to_str(), determine_task_relation(&task, current_user.user_id), &task.task_type).await? {
                gate_handover(db, current_user, "move", &task, true).await?;
            }
        } else if old_status.category == "review"
            && status.category != "review"
            && handover_gate_required(db, task.project_id, false, role.to_str(), determine_task_relation(&task, current_user.user_id), &task.task_type).await?
        {
            gate_handover(db, current_user, "move", &task, false).await?;
        }
    }
    let txn = db.begin().await?;
    // 项目级排他:防止并发移动交错读写同一列造成重复或空洞 position。
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtext($1))",
        [task.project_id.to_string().into()],
    ))
    .await?;
    let same_column = status.id == task.status_id;
    let mut column = column_task_ids(&txn, task.project_id, status.id, None).await?;
    let current_index = column.iter().position(|id| *id == task.id);
    column.retain(|id| *id != task.id);
    let insert_index = (request.position as usize).min(column.len());
    if same_column && current_index == Some(insert_index) {
        txn.rollback().await?;
        let mut view = TaskView::from(task);
        hydrate_user_names(db, std::slice::from_mut(&mut view)).await?;
        return Ok(view);
    }
    column.insert(insert_index, task.id);
    for (index, id) in column.iter().enumerate() {
        let mut active = tasks::ActiveModel { id: Set(*id), ..Default::default() };
        active.position = Set(index as i64);
        active.update(&txn).await?;
    }
    let old_status_id = task.status_id;
    let mut active: tasks::ActiveModel = task.clone().into_active_model();
    if !same_column {
        active.status_id = Set(status.id);
    }
    apply_resolution_on_transition(&mut active, &task, &status.category, request.resolution)?;
    active.updated_at = Set(Utc::now());
    let updated = active.update(&txn).await?;
    if enters_done {
        auto_log_completion_work(&txn, current_user, &updated, request.actual_hours, request.work_log_note.as_deref()).await?;
        // 子任务完成 → 主任务未取消子任务全部完成时，提醒负责人填交接单、推进评审（agentd 触发源）。
        if updated.parent_task_id.is_some() {
            notify_parent_ready_if_all_done(db, &txn, current_user, &updated).await?;
        }
    }
    // 里程碑达成检查：看板拖拽与详情页 transition 两条入口口径一致。
    if let Some(mid) = updated.milestone_id {
        let _ = super::super::milestones::service::notify_milestone_reached_on_transition(&txn, mid, current_user, &old_status.category, &status.category).await;
    }
    // 周期「建议关闭」检查：详情页改状态（`transition`）与看板拖拽两条入口必须一致（projecty-agent/docs/23 §7.8）。
    // 同样仅 enters_done 触发（见 transition 里的说明）。
    if enters_done {
        let active_period_ids = super::super::periods::service::active_periods_for_task(&txn, updated.id).await.unwrap_or_default();
        for pid in active_period_ids {
            let _ = super::super::periods::service::suggest_close_for_period(&txn, pid, current_user).await;
        }
    }
    // 进完成类 ⇒ 被它阻塞的任务里「最后一个阻塞也解除了」的可以开工了（projecty-agent/docs/23 §7.7）
    if enters_done {
        notify_unblocked(db, &txn, current_user, &updated, UnblockCause::Completed).await?;
    }
    // 出完成类 ⇒ 反向:被它阻塞的任务重新被压上石头,通知其负责人产出依据可能变化
    if leaves_done {
        notify_reblocked(db, &txn, current_user, &updated, &status.name).await?;
    }
    if !same_column {
        // 出「评审中」后把本轮结论写回交接单（approved = 去了完成列）。
        if old_status.category == "review" && status.category != "review" {
            mark_reviewed_handover(&txn, &task, status.category == "done").await?;
        }
        compact_column(&txn, task.project_id, old_status_id).await?;
        notify_transition(db, &txn, current_user, &task, &status.name, old_status.category != "review" && status.category == "review").await?;
    }
    write_task_log(
        &txn,
        current_user,
        &updated,
        "move",
        format!("移动任务 {} 到列下标 {insert_index}", updated.task_key),
        json!({ "from_status_id": old_status_id, "to_status_id": status.id, "position": insert_index }),
        Some(serde_json::to_value(&task)?),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    // docs/21 D6：非负责人跨列拖拽（= 改状态）→ 额外越界留痕（同列重排不算）。
    if !same_column && is_out_of_scope_override(role, &task, current_user.user_id) {
        write_override_log(
            &txn,
            current_user,
            &updated,
            "status",
            json!({ "from_status_id": old_status_id, "to_status_id": status.id, "actor_role": role.to_str() }),
        )
        .await?;
    }
    txn.commit().await?;
    let mut view = TaskView::from(updated);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    Ok(view)
}

/// 删除 / 恢复任务的收件人 = 任务相关人（负责人 / 创建人 / 评审人）∪ **项目负责人**。
///
/// ⚠️ 必须带上项目负责人：`notify` 内部会排除操作者本人，所以「**我自己删自己的任务**」时
/// `task_audience` 里只剩别人、本人被排除 ⇒ 若不加项目负责人，这条路径一个人都通知不到
/// （用户口径 2026-10-11）。
async fn deletion_recipients<C>(conn: &C, task: &tasks::Model) -> Result<Vec<Uuid>, TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut ids = notification_service::task_audience(task);
    ids.extend(notification_service::project_manager_ids(conn, task.project_id).await?);
    Ok(ids)
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: DeleteTaskRequest) -> Result<(), TaskError> {
    let task = find_task(db, task_key, false).await?;
    // 删除是破坏性操作,权限高于普通编辑:仅项目管理员(含超管)或任务创建人可删。
    let role = require_write_role(db, current_user, task.project_id, "logical_delete", Some(task.id)).await?;
    if !role.can_manage_project() && task.reporter_id != current_user.user_id {
        return Err(TaskError::ForbiddenAction(
            "仅项目管理员或任务创建人可以删除任务。".to_owned(),
        ));
    }
    ensure_project_open_by_id(db, task.project_id).await?;
    let active_subtasks = tasks::Entity::find()
        .filter(tasks::Column::ParentTaskId.eq(task.id))
        .filter(tasks::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    if !task_rules::can_delete_parent_task(active_subtasks) {
        return Err(TaskError::Conflict("父任务仍有未删除的子任务".to_owned()));
    }
    let txn = db.begin().await?;
    // 级联物理删交接单条目:交接单文档本身留着(软删),解除 wiki 绑定,用户之后可自由从 wiki 侧删。
    task_handovers::Entity::delete_many().filter(task_handovers::Column::TaskId.eq(task.id)).exec(&txn).await?;
    let now = Utc::now();
    let mut active: tasks::ActiveModel = task.clone().into_active_model();
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.delete_reason = Set(request.reason.clone());
    active.updated_at = Set(now);
    let deleted = active.update(&txn).await?;
    // 任务被删 ⇒ 挂在这条任务上的待审批单作废（否则队列里会留下永远批不动的卡）。
    super::pending_change::cancel_for_task(&txn, deleted.id, Some(current_user.user_id), "任务已删除，审批单作废", now).await?;
    write_task_log(
        &txn,
        current_user,
        &deleted,
        "logical_delete",
        format!("逻辑删除任务 {}", deleted.task_key),
        json!({ "reason": request.reason }),
        Some(serde_json::to_value(&task)?),
        serde_json::to_value(&deleted).ok(),
    )
    .await?;
    // 任务被删：**别人删我的任务** ⇒ 通知任务相关人（负责人/创建人/评审人）；
    // **我自己删** ⇒ 操作者被 `notify` 排除，靠项目负责人兜底（用户口径 2026-10-11）。
    // 仍发 webhook（`KIND_DELETED` → `task.deleted`）。
    {
        let project = projects::Entity::find_by_id(task.project_id).one(&txn).await?.ok_or(TaskError::NotFound)?;
        let actor_name = actor_display_name(db, current_user.user_id).await?;
        let recipients = deletion_recipients(&txn, &deleted).await?;
        let _ = notification_service::notify(
            &txn,
            &recipients,
            current_user,
            &actor_name,
            &deleted,
            &project.project_key,
            notification_service::KIND_DELETED,
            format!("{actor_name} 删除了 {}「{}」", deleted.task_key, deleted.title),
        )
        .await;
    }
    // ⚠️ 删掉一个前置 ⇒ 被它阻塞的后置任务**实际已能开工**（`has_unfinished_blocker` 把软删的
    // 前置当作不阻塞），所以这里要和「完成前置」一样通知后置任务的负责人（projecty-agent/docs/23 §7.8）。
    notify_unblocked(db, &txn, current_user, &deleted, UnblockCause::Deleted).await?;
    txn.commit().await?;
    Ok(())
}

pub async fn restore(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<TaskView, TaskError> {
    let task = find_task(db, task_key, true).await?;
    require_write_role(db, current_user, task.project_id, "restore", Some(task.id)).await?;
    ensure_project_open_by_id(db, task.project_id).await?;
    let txn = db.begin().await?;
    let mut active: tasks::ActiveModel = task.clone().into_active_model();
    active.deleted_at = Set(None);
    active.deleted_by = Set(None);
    active.delete_reason = Set(None);
    active.updated_at = Set(Utc::now());
    let restored = active.update(&txn).await?;
    write_task_log(
        &txn,
        current_user,
        &restored,
        "restore",
        format!("恢复任务 {}", restored.task_key),
        json!({ "restored": true }),
        Some(serde_json::to_value(&task)?),
        serde_json::to_value(&restored).ok(),
    )
    .await?;
    // 恢复与删除**对称**（用户口径 2026-10-11）：删除会通知，恢复不通知的话，负责人会以为任务还在删着。
    {
        let project = projects::Entity::find_by_id(task.project_id).one(&txn).await?.ok_or(TaskError::NotFound)?;
        let actor_name = actor_display_name(db, current_user.user_id).await?;
        let recipients = deletion_recipients(&txn, &restored).await?;
        let _ = notification_service::notify(
            &txn,
            &recipients,
            current_user,
            &actor_name,
            &restored,
            &project.project_key,
            notification_service::KIND_RESTORED,
            format!("{actor_name} 恢复了 {}「{}」", restored.task_key, restored.title),
        )
        .await;
    }
    txn.commit().await?;
    let mut view = TaskView::from(restored);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    Ok(view)
}

// ---------- 彻底删除(回收站终点) ----------

/// purge 查询参数,与项目 purge 同型:默认 true 只演习,真删必须显式传 `dry_run=false`。
#[derive(Debug, Deserialize)]
pub struct TaskPurgeQuery {
    pub dry_run: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskPurgeManifest {
    pub task_id: Uuid,
    pub task_key: String,
    pub task_title: String,
    pub project_key: String,
    pub dry_run: bool,
    /// 连带彻底删除的(已逻辑删除)子任务数。结构只有两层,父任务软删时其子任务必然已软删 ⇒ 子树口径安全。
    pub subtask_count: u64,
    pub tables: Vec<PurgeTableCount>,
    pub total_rows: u64,
}

/// 彻底删除:物理删除回收站里的任务(含其已逻辑删除的子任务)及附属数据,**不可逆**。
///
/// - 仅超管;任务必须先逻辑删除(恢复走 `restore`)。
/// - `dry_run=true` 只统计不删,步骤定义与真删完全同源,演习结果可信。
/// - `operation_logs` / `email_deliveries` 保留(审计与外发历史);purge 动作本身写一条审计日志。
/// - `storage_files` 不直接删:`task_attachments` / 上传会话清零后,文件由存储 GC 周期任务回收。
/// - 口径为**子树**:父任务 + 其全部(必然已软删的)子任务;子任务单独 purge 就只删自己。
pub async fn purge(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, dry_run: bool) -> Result<TaskPurgeManifest, TaskError> {
    if !current_user.system_role.is_super_admin() {
        return Err(TaskError::Forbidden);
    }
    let task = find_task(db, task_key, true).await?;
    if task.deleted_at.is_none() {
        return Err(TaskError::Conflict("只能彻底删除回收站里的任务(请先逻辑删除)".to_owned()));
    }
    // 防御:软删时已挡「父任务仍有未删除的子任务」,这里再挡一次并发/直改库留下的缝隙。
    let alive_children = tasks::Entity::find()
        .filter(tasks::Column::ParentTaskId.eq(task.id))
        .filter(tasks::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    if alive_children > 0 {
        return Err(TaskError::Conflict("存在未删除的子任务:请先逻辑删除子任务,再彻底删除主任务".to_owned()));
    }
    // 子树 id/键集:父任务 + 全部子任务(已保证都是软删状态)。物理删除不筛 deleted_at。
    let children = tasks::Entity::find().filter(tasks::Column::ParentTaskId.eq(task.id)).all(db).await?;
    let subtask_count = children.len() as u64;
    let mut task_ids: Vec<Uuid> = Vec::with_capacity(children.len() + 1);
    task_ids.push(task.id);
    task_ids.extend(children.iter().map(|child| child.id));
    let mut task_keys: Vec<String> = Vec::with_capacity(children.len() + 1);
    task_keys.push(task.task_key.clone());
    task_keys.extend(children.iter().map(|child| child.task_key.clone()));
    let session_ids = collect_purge_ids(db, "SELECT id FROM attachment_upload_sessions WHERE task_id = ANY($1)", vec![task_ids.clone().into()]).await?;

    // 步骤表:(表名, FROM 起的 SQL 片段, 参数, 是否级联统计)。顺序即删除顺序:
    // pending_changes 对 tasks 是 NO ACTION 外键,必须最先;
    // 级联统计(task_handovers / task_wiki_links 走 tasks 外键 CASCADE)必须排在 tasks 删除之前,只统计不执行。
    let steps: Vec<(&str, &str, Vec<sea_orm::Value>, bool)> = vec![
        ("pending_changes", "pending_changes WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("attachment_upload_chunks", "attachment_upload_chunks WHERE session_id = ANY($1)", vec![session_ids.into()], false),
        ("attachment_upload_sessions", "attachment_upload_sessions WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        (
            "task_dependencies",
            "task_dependencies WHERE task_id = ANY($1) OR depends_on_task_id = ANY($1)",
            vec![task_ids.clone().into()],
            false,
        ),
        ("custom_field_values", "custom_field_values WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_labels", "task_labels WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_periods", "task_periods WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_attachments", "task_attachments WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_comments", "task_comments WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("work_logs", "work_logs WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        // wiki_references.target_id 是多态目标(文档或任务),只清指向本任务的;source_wiki_id 侧归 wiki 自己管。
        ("wiki_references", "wiki_references WHERE target_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("notifications", "notifications WHERE task_key = ANY($1)", vec![task_keys.into()], false),
        ("task_handovers", "task_handovers WHERE task_id = ANY($1)", vec![task_ids.clone().into()], true),
        ("task_wiki_links", "task_wiki_links WHERE task_id = ANY($1)", vec![task_ids.clone().into()], true),
        ("tasks", "tasks WHERE id = ANY($1)", vec![task_ids.into()], false),
    ];

    let mut tables: Vec<PurgeTableCount> = Vec::with_capacity(steps.len());
    if dry_run {
        for (table, from_where, values, cascade) in &steps {
            tables.push(PurgeTableCount {
                table: (*table).to_owned(),
                count: count_purge_step(db, from_where, values.clone()).await?,
                cascade: *cascade,
            });
        }
    } else {
        let old = serde_json::to_value(&task)?;
        let txn = db.begin().await?;
        for (table, from_where, values, cascade) in &steps {
            let count = if *cascade {
                count_purge_step(&txn, from_where, values.clone()).await?
            } else {
                delete_purge_step(&txn, from_where, values.clone()).await?
            };
            tables.push(PurgeTableCount {
                table: (*table).to_owned(),
                count,
                cascade: *cascade,
            });
        }
        // 审计行在 tasks 删除后写也没问题(operation_logs.task_id 无外键),但放在事务内与删除同生共死。
        write_task_log(
            &txn,
            current_user,
            &task,
            "purge",
            if subtask_count > 0 {
                format!("彻底删除任务 {}({})及 {} 个子任务", task.task_key, task.title, subtask_count)
            } else {
                format!("彻底删除任务 {}({})", task.task_key, task.title)
            },
            json!({ "dry_run": false, "subtask_count": subtask_count, "tables": serde_json::to_value(&tables)? }),
            Some(old),
            None,
        )
        .await?;
        txn.commit().await?;
    }
    let project = projects::Entity::find_by_id(task.project_id).one(db).await?;
    let total_rows = tables.iter().map(|row| row.count).sum();
    Ok(TaskPurgeManifest {
        task_id: task.id,
        task_key: task.task_key.clone(),
        task_title: task.title.clone(),
        project_key: project.map(|row| row.project_key).unwrap_or_default(),
        dry_run,
        subtask_count,
        tables,
        total_rows,
    })
}

async fn collect_purge_ids(db: &DatabaseConnection, sql: &str, values: Vec<sea_orm::Value>) -> Result<Vec<Uuid>, TaskError> {
    let rows = db.query_all_raw(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)).await?;
    Ok(rows.into_iter().filter_map(|row| row.try_get::<Uuid>("", "id").ok()).collect())
}

async fn count_purge_step<C: ConnectionTrait + Send + Sync>(conn: &C, from_where: &str, values: Vec<sea_orm::Value>) -> Result<u64, TaskError> {
    let row = conn
        .query_one_raw(Statement::from_sql_and_values(DatabaseBackend::Postgres, format!("SELECT count(*) AS c FROM {from_where}"), values))
        .await?
        .ok_or_else(|| TaskError::InvalidInput("purge 计数查询异常".to_owned()))?;
    Ok(row.try_get::<i64>("", "c").unwrap_or(0) as u64)
}

async fn delete_purge_step<C: ConnectionTrait + Send + Sync>(conn: &C, from_where: &str, values: Vec<sea_orm::Value>) -> Result<u64, TaskError> {
    Ok(conn
        .execute_raw(Statement::from_sql_and_values(DatabaseBackend::Postgres, format!("DELETE FROM {from_where}"), values))
        .await?
        .rows_affected())
}

pub async fn subtasks(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<Vec<TaskView>, TaskError> {
    let parent = find_task(db, task_key, false).await?;
    require_read_role(db, current_user, parent.project_id).await?;
    let mut items: Vec<TaskView> = tasks::Entity::find()
        .filter(tasks::Column::ParentTaskId.eq(parent.id))
        .filter(tasks::Column::DeletedAt.is_null())
        .order_by_asc(tasks::Column::TaskNumber)
        .all(db)
        .await?
        .into_iter()
        .map(TaskView::from)
        .collect();
    hydrate_views(db, &mut items).await?;
    Ok(items)
}

fn ensure_project_open(project: &projects::Model) -> Result<(), TaskError> {
    if project.archived_at.is_some() {
        Err(TaskError::Conflict("归档项目不能新增或修改任务".to_owned()))
    } else {
        Ok(())
    }
}

async fn ensure_project_open_by_id(db: &DatabaseConnection, project_id: Uuid) -> Result<(), TaskError> {
    let project = projects::Entity::find_by_id(project_id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TaskError::NotFound)?;
    ensure_project_open(&project)
}

pub(crate) async fn find_project(db: &DatabaseConnection, project_key: &str) -> Result<projects::Model, TaskError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TaskError::NotFound)
}

pub async fn find_task(db: &DatabaseConnection, task_key: &str, include_deleted: bool) -> Result<tasks::Model, TaskError> {
    let mut query = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(task_key));
    if !include_deleted {
        query = query.filter(tasks::Column::DeletedAt.is_null());
    }
    query.one(db).await?.ok_or(TaskError::NotFound)
}

pub(crate) async fn user_can_read_project(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<bool, sea_orm::DbErr> {
    match effective_role(db, current_user, project_id).await {
        Ok(role) => Ok(role.can_read_project()),
        Err(TaskError::Database(error)) => Err(error),
        Err(_) => Ok(false),
    }
}

async fn require_read_role(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<EffectiveProjectRole, TaskError> {
    let role = effective_role(db, current_user, project_id).await?;
    authz::require_project_read(role).map_err(|_| TaskError::Forbidden)?;
    Ok(role)
}

/// 写操作权限闸（Member+）。被拦时额外留一条 result='blocked' 审计：
/// 越权 403 与规则拦截（gate_*）同等留痕，管理者能在审计里看到「谁试图越权写、被拦在哪一步」,
/// 而不是只有当事人收到一次 403。action 与成功路径的审计动作名一致（create/update/transition/...）。
async fn require_write_role(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid, action: &str, task_id: Option<Uuid>) -> Result<EffectiveProjectRole, TaskError> {
    let role = effective_role(db, current_user, project_id).await?;
    if authz::require_task_write(role).is_err() {
        let reason = "没有当前项目的任务操作权限（越权写操作被拦截）".to_owned();
        let _ = write_blocked_log(db, current_user, action, Some(project_id), task_id, reason).await;
        return Err(TaskError::Forbidden);
    }
    Ok(role)
}

async fn effective_role(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<EffectiveProjectRole, TaskError> {
    if current_user.system_role.is_super_admin() {
        return Ok(EffectiveProjectRole::SuperAdmin);
    }
    authz::resolve_effective_project_role(db, current_user.user_id, project_id).await.map_err(TaskError::Database)
}

async fn find_status_for_create<C: ConnectionTrait + Send + Sync>(conn: &C, project_id: Uuid, status_id: Option<Uuid>) -> Result<project_statuses::Model, TaskError> {
    let query = project_statuses::Entity::find().filter(project_statuses::Column::ProjectId.eq(project_id));
    if let Some(status_id) = status_id {
        return query
            .filter(project_statuses::Column::Id.eq(status_id))
            .one(conn)
            .await?
            .ok_or_else(|| TaskError::InvalidInput("目标状态不属于当前项目".to_owned()));
    }
    query
        .order_by_asc(project_statuses::Column::SortOrder)
        .one(conn)
        .await?
        .ok_or_else(|| TaskError::Conflict("当前项目还没有任务状态".to_owned()))
}

#[derive(Debug, FromQueryResult)]
struct NextTaskNumber {
    task_number_seed: i64,
}

async fn next_task_number<C: ConnectionTrait + Send + Sync>(conn: &C, project_id: Uuid) -> Result<i64, TaskError> {
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE projects SET task_number_seed = task_number_seed + 1, updated_at = CURRENT_TIMESTAMP WHERE id = $1 AND deleted_at IS NULL RETURNING task_number_seed",
        [project_id.into()],
    );
    NextTaskNumber::find_by_statement(statement)
        .one(conn)
        .await?
        .map(|value| value.task_number_seed)
        .ok_or(TaskError::NotFound)
}

/// 目标列的下一个顺位:MAX(position)+1,空列返回 0。
async fn next_position_in_column<C: ConnectionTrait + Send + Sync>(conn: &C, project_id: Uuid, status_id: Uuid) -> Result<i64, TaskError> {
    let max = tasks::Entity::find()
        .filter(tasks::Column::ProjectId.eq(project_id))
        .filter(tasks::Column::StatusId.eq(status_id))
        .filter(tasks::Column::DeletedAt.is_null())
        .select_only()
        .column_as(tasks::Column::Position.max(), "max_position")
        .into_tuple::<Option<i64>>()
        .one(conn)
        .await?;
    Ok(max.flatten().unwrap_or(-1) + 1)
}

/// 状态列的任务 id 顺序:position 优先,task_number 兜底排序。
async fn column_task_ids<C: ConnectionTrait + Send + Sync>(conn: &C, project_id: Uuid, status_id: Uuid, exclude_task_id: Option<Uuid>) -> Result<Vec<Uuid>, TaskError> {
    let mut query = tasks::Entity::find()
        .filter(tasks::Column::ProjectId.eq(project_id))
        .filter(tasks::Column::StatusId.eq(status_id))
        .filter(tasks::Column::DeletedAt.is_null())
        .order_by_asc(tasks::Column::Position)
        .order_by_asc(tasks::Column::TaskNumber);
    if let Some(exclude_task_id) = exclude_task_id {
        query = query.filter(tasks::Column::Id.ne(exclude_task_id));
    }
    Ok(query.all(conn).await?.into_iter().map(|task| task.id).collect())
}

/// 列内重编号为 0..n 连续值,用于移出任务后收口空档。
async fn compact_column<C: ConnectionTrait + Send + Sync>(conn: &C, project_id: Uuid, status_id: Uuid) -> Result<(), TaskError> {
    let ids = column_task_ids(conn, project_id, status_id, None).await?;
    for (index, id) in ids.iter().enumerate() {
        let mut active = tasks::ActiveModel { id: Set(*id), ..Default::default() };
        active.position = Set(index as i64);
        active.update(conn).await?;
    }
    Ok(())
}

/// 视图回填统一入口:负责人/评审人姓名、标签、周期、里程碑、子任务进度,一次批量补齐。
/// diff 涉及 period_ids 时把改前周期集合补进 old 快照（period_ids 不是 tasks 表列，
/// `serde_json::to_value(&task)` 里没有这项）。L1 回执与 L2 审批单共用。
async fn old_with_period_ids(db: &DatabaseConnection, task_id: Uuid, diff: &serde_json::Map<String, serde_json::Value>, old: &serde_json::Value) -> Result<serde_json::Value, TaskError> {
    let mut old_json = old.clone();
    if diff.contains_key("period_ids") {
        let ids: Vec<Uuid> = task_periods::Entity::find()
            .filter(task_periods::Column::TaskId.eq(task_id))
            .all(db)
            .await?
            .into_iter()
            .map(|link| link.period_id)
            .collect();
        old_json["period_ids"] = json!(ids);
    }
    Ok(old_json)
}

pub(super) async fn hydrate_views(db: &DatabaseConnection, views: &mut [TaskView]) -> Result<(), TaskError> {
    hydrate_user_names(db, views).await?;
    hydrate_task_labels(db, views).await?;
    hydrate_task_periods(db, views).await?;
    hydrate_milestone_names(db, views).await?;
    hydrate_task_stats(db, views).await?;
    hydrate_dependency_stats(db, views).await?;
    Ok(())
}

/// 批量回填里程碑显示名:合并去重 milestone_id 集合后单查 milestones,避免逐任务 N+1。
async fn hydrate_milestone_names(db: &DatabaseConnection, views: &mut [TaskView]) -> Result<(), TaskError> {
    let ids: HashSet<Uuid> = views.iter().filter_map(|view| view.milestone_id).collect();
    if ids.is_empty() {
        return Ok(());
    }
    let names: HashMap<Uuid, String> = milestones::Entity::find()
        .filter(milestones::Column::Id.is_in(ids))
        .filter(milestones::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| (m.id, m.name))
        .collect();
    for view in views {
        view.milestone_name = view.milestone_id.and_then(|id| names.get(&id).cloned());
    }
    Ok(())
}

/// 子任务进度统计:一条聚合 SQL 按 parent 分组,done 类状态计完成。
async fn hydrate_task_stats(db: &DatabaseConnection, views: &mut [TaskView]) -> Result<(), TaskError> {
    #[derive(Debug, FromQueryResult)]
    struct SubtaskStat {
        parent_task_id: Uuid,
        total: i64,
        done: i64,
    }
    let parent_ids: Vec<Uuid> = views.iter().filter(|view| view.parent_task_id.is_none()).map(|view| view.id).collect();
    if parent_ids.is_empty() {
        return Ok(());
    }
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.parent_task_id AS parent_task_id, COUNT(*) AS total, COUNT(*) FILTER (WHERE ps.category = 'done') AS done FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.parent_task_id = ANY($1) AND t.deleted_at IS NULL GROUP BY t.parent_task_id",
        [parent_ids.into()],
    );
    let stats: HashMap<Uuid, (i64, i64)> = SubtaskStat::find_by_statement(statement)
        .all(db)
        .await?
        .into_iter()
        .map(|row| (row.parent_task_id, (row.total, row.done)))
        .collect();
    for view in views.iter_mut() {
        if view.parent_task_id.is_none() {
            let (total, done) = stats.get(&view.id).cloned().unwrap_or((0, 0));
            view.subtask_total = total;
            view.subtask_done = done;
        }
    }
    Ok(())
}

/// 依赖阻塞统计:双向各一条聚合 SQL,只计「未完成」一端的边 (语义对齐 list_project_dependencies 的 is_done)。
/// blocker 已软删的边不计 (对齐该接口 related 查询过滤 deleted_at 的行为)。
async fn hydrate_dependency_stats(db: &DatabaseConnection, views: &mut [TaskView]) -> Result<(), TaskError> {
    #[derive(Debug, FromQueryResult)]
    struct DependencyStat {
        task_id: Uuid,
        open_count: i64,
    }
    let ids: Vec<Uuid> = views.iter().map(|view| view.id).collect();
    if ids.is_empty() {
        return Ok(());
    }
    // blocked_by_open: 本任务被阻塞, 且 blocker 未完成 (category <> 'done') 的边数。
    let blocked_by: HashMap<Uuid, i64> = DependencyStat::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT td.task_id AS task_id, COUNT(*) AS open_count FROM task_dependencies td JOIN tasks bt ON bt.id = td.depends_on_task_id AND bt.deleted_at IS NULL JOIN project_statuses bs ON bs.id = bt.status_id AND bs.category <> 'done' WHERE td.task_id = ANY($1) GROUP BY td.task_id",
        [ids.clone().into()],
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|row| (row.task_id, row.open_count))
    .collect();
    // blocks_open: 本任务阻塞别人, 且被阻塞方未完成的边数。与 blocked_by_open 镜像: 前置 (本任务) 未完成阻塞关系才成立 ——
    // 前置完成后徽标即消失, 不给已完成任务挂「仍在阻塞别人」的误导信号 (另一端此时也不再显示「被阻塞」)。
    let blocks: HashMap<Uuid, i64> = DependencyStat::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT td.depends_on_task_id AS task_id, COUNT(*) AS open_count FROM task_dependencies td JOIN tasks kt ON kt.id = td.task_id AND kt.deleted_at IS NULL JOIN project_statuses ks ON ks.id = kt.status_id AND ks.category <> 'done' JOIN tasks mt ON mt.id = td.depends_on_task_id JOIN project_statuses ms ON ms.id = mt.status_id AND ms.category <> 'done' WHERE td.depends_on_task_id = ANY($1) GROUP BY td.depends_on_task_id",
        [ids.into()],
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|row| (row.task_id, row.open_count))
    .collect();
    for view in views.iter_mut() {
        view.blocked_by_open_count = blocked_by.get(&view.id).cloned().unwrap_or(0);
        view.blocks_open_count = blocks.get(&view.id).cloned().unwrap_or(0);
    }
    Ok(())
}

/// 批量回填负责人/评审人显示名:合并去重 id 集合后单查 users,避免逐任务 N+1。
async fn hydrate_user_names(db: &DatabaseConnection, views: &mut [TaskView]) -> Result<(), TaskError> {
    let mut ids: HashSet<Uuid> = views.iter().filter_map(|view| view.assignee_id).collect();
    ids.extend(views.iter().filter_map(|view| view.reviewer_id));
    if ids.is_empty() {
        return Ok(());
    }
    let names: HashMap<Uuid, String> = users::Entity::find()
        .filter(users::Column::Id.is_in(ids))
        .all(db)
        .await?
        .into_iter()
        .map(|user| (user.id, user.display_name))
        .collect();
    for view in views {
        view.assignee_name = view.assignee_id.and_then(|id| names.get(&id).cloned());
        view.reviewer_name = view.reviewer_id.and_then(|id| names.get(&id).cloned());
    }
    Ok(())
}

/// 批量回填任务标签:先查关联行再查标签本体,两次查询组装,避免逐任务 N+1。
async fn hydrate_task_labels(db: &DatabaseConnection, views: &mut [TaskView]) -> Result<(), TaskError> {
    let task_ids: Vec<Uuid> = views.iter().map(|view| view.id).collect();
    if task_ids.is_empty() {
        return Ok(());
    }
    let links = task_labels::Entity::find().filter(task_labels::Column::TaskId.is_in(task_ids)).all(db).await?;
    let label_ids: HashSet<Uuid> = links.iter().map(|link| link.label_id).collect();
    let names: HashMap<Uuid, String> = if label_ids.is_empty() {
        HashMap::new()
    } else {
        labels::Entity::find()
            .filter(labels::Column::Id.is_in(label_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|label| (label.id, label.name))
            .collect()
    };
    let mut by_task: HashMap<Uuid, Vec<LabelLite>> = HashMap::new();
    for link in links {
        if let Some(name) = names.get(&link.label_id) {
            by_task.entry(link.task_id).or_default().push(LabelLite {
                id: link.label_id,
                name: name.clone(),
            });
        }
    }
    for view in views {
        let mut attached = by_task.remove(&view.id).unwrap_or_default();
        attached.sort_by(|a, b| a.name.cmp(&b.name));
        view.labels = attached;
    }
    Ok(())
}

/// 批量回填任务周期关联:先查关联行再查周期本体,两次查询组装,避免逐任务 N+1。
async fn hydrate_task_periods(db: &DatabaseConnection, views: &mut [TaskView]) -> Result<(), TaskError> {
    let task_ids: Vec<Uuid> = views.iter().map(|view| view.id).collect();
    if task_ids.is_empty() {
        return Ok(());
    }
    let links = task_periods::Entity::find().filter(task_periods::Column::TaskId.is_in(task_ids)).all(db).await?;
    let period_ids: HashSet<Uuid> = links.iter().map(|link| link.period_id).collect();
    let periods_by_id: HashMap<Uuid, periods::Model> = if period_ids.is_empty() {
        HashMap::new()
    } else {
        periods::Entity::find()
            .filter(periods::Column::Id.is_in(period_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|period| (period.id, period))
            .collect()
    };
    let mut by_task: HashMap<Uuid, Vec<PeriodLite>> = HashMap::new();
    for link in links {
        if let Some(period) = periods_by_id.get(&link.period_id) {
            by_task.entry(link.task_id).or_default().push(PeriodLite {
                id: period.id,
                name: period.name.clone(),
                status: period.status.clone(),
                start_date: period.start_date,
                deferred_at: link.deferred_at,
            });
        }
    }
    for view in views {
        let mut attached = by_task.remove(&view.id).unwrap_or_default();
        // 按周期开始日期(缺省取周期创建日期)升序,周期足迹按时间线展示。
        attached.sort_by_key(|lite| periods_by_id.get(&lite.id).map(|period| period.start_date.unwrap_or(period.created_at.date_naive())));
        view.periods = attached;
    }
    Ok(())
}

/// 操作者显示名,通知文案快照用。
async fn actor_display_name(db: &DatabaseConnection, user_id: Uuid) -> Result<String, TaskError> {
    let user = users::Entity::find_by_id(user_id).one(db).await?.ok_or(TaskError::NotFound)?;
    Ok(user.display_name)
}

/// 事务内写一条任务事件通知,文案按类型生成快照。
async fn notify_task_event<C>(conn: &C, recipient_ids: &[Uuid], actor: &CurrentUser, actor_name: &str, task: &tasks::Model, project_key: &str, kind: &str) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let summary = match kind {
        notification_service::KIND_ASSIGNED => {
            format!("{actor_name} 将 {}「{}」分配给你", task.task_key, task.title)
        }
        notification_service::KIND_REVIEW_REQUESTED => {
            format!("{actor_name} 指定你评审 {}「{}」", task.task_key, task.title)
        }
        _ => return Ok(()),
    };
    Ok(notification_service::notify(conn, recipient_ids, actor, actor_name, task, project_key, kind, summary).await?)
}

/// 流转通知。平时是「负责人、创建人、评审人都收到」的泛化状态变更(通知服务内部去重并排除操作者);
/// **进「评审中」时例外**:评审人收**专门**那条「待你评审」,并把他从泛化通知的收件人里摘掉 ——
/// 同一次动作不让评审人收两条。`entering_review` 由两个入口(流转 / 看板拖拽)各自算好传进来。
async fn notify_transition<C>(db: &DatabaseConnection, conn: &C, actor: &CurrentUser, task: &tasks::Model, status_name: &str, entering_review: bool) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let actor_name = actor_display_name(db, actor.user_id).await?;
    let project = projects::Entity::find_by_id(task.project_id).one(db).await?.ok_or(TaskError::NotFound)?;
    let mut audience = notification_service::task_audience(task);
    if entering_review {
        if let Some(reviewer_id) = task.reviewer_id {
            // 评审人只收这条专门文案;类型沿用 review_requested(前端徽章 / Webhook 事件都已支持)。
            audience.retain(|id| *id != reviewer_id);
            let summary = format!("{actor_name} 请你评审 {}「{}」", task.task_key, task.title);
            notification_service::notify(
                conn,
                &[reviewer_id],
                actor,
                &actor_name,
                task,
                &project.project_key,
                notification_service::KIND_REVIEW_REQUESTED,
                summary,
            )
            .await?;
        } else {
            // 兜底:没有评审人却进了「评审中」(历史遗留 / 绕过门槛的路径)。门槛已尽量拦截,
            // 这里再给创建人补一条「该补位」的提示,避免任务卡在评审无人接单。
            let summary = format!("{actor_name} 将 {}「{}」流转为评审中，但该任务尚未指定评审人，请及时补充", task.task_key, task.title);
            notification_service::notify(
                conn,
                &[task.reporter_id],
                actor,
                &actor_name,
                task,
                &project.project_key,
                notification_service::KIND_REVIEW_REQUESTED,
                summary,
            )
            .await?;
        }
    }
    let summary = format!("{actor_name} 将 {}「{}」流转为 {status_name}", task.task_key, task.title);
    Ok(notification_service::notify(conn, &audience, actor, &actor_name, task, &project.project_key, notification_service::KIND_STATUS_CHANGED, summary).await?)
}

/// 「前置没了，你可以开工了」的**起因**。两种起因文案不同，其余逻辑一致。
#[derive(Clone, Copy)]
enum UnblockCause {
    /// 前置任务**完成**（流转进完成类）。
    Completed,
    /// 前置任务被**删除**（软删 ⇒ 依赖不再算阻塞，见 `has_unfinished_blocker`）。
    Deleted,
}

impl UnblockCause {
    /// 文案前缀，如「小明 完成了 PRJ-1「…」」/「小明 删除了前置任务 PRJ-1「…」」。
    fn phrase(self, actor_name: &str, task: &tasks::Model) -> String {
        match self {
            UnblockCause::Completed => format!("{actor_name} 完成了 {}「{}」", task.task_key, task.title),
            UnblockCause::Deleted => format!("{actor_name} 删除了前置任务 {}「{}」", task.task_key, task.title),
        }
    }
}

/// 前置没了（完成 / 被删）⇒ 把被它阻塞、且**已无其他未完成前置**的任务，通知其负责人（projecty-agent/docs/23 §7.7 / §7.8）。
///
/// 为什么只在「最后一个」才发：一条任务可能被多个前置阻塞，前几个没了时它仍然开不了工，
/// 那时发通知只会变成噪声。
///
/// ⚠️ 判「前置是否已完成」看的是**状态列的 `category == "done"`**（与看板语义一致）：
/// `canceled` **不算**完成 ⇒ 取消掉一个前置**不会**放行后置 —— 依赖的那件事根本没发生，
/// 该不该开工是人的判断，不能由系统替它宣布「前置已清」。
/// 而**删除**前置**会**放行后置（`has_unfinished_blocker` 跳过软删的前置）⇒ 删除路径也必须调这里。
async fn notify_unblocked<C>(db: &DatabaseConnection, conn: &C, actor: &CurrentUser, trigger: &tasks::Model, cause: UnblockCause) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let dependents = task_dependencies::Entity::find().filter(task_dependencies::Column::DependsOnTaskId.eq(trigger.id)).all(conn).await?;
    if dependents.is_empty() {
        return Ok(());
    }
    let actor_name = actor_display_name(db, actor.user_id).await?;
    let project = projects::Entity::find_by_id(trigger.project_id).one(db).await?.ok_or(TaskError::NotFound)?;
    for dependency in dependents {
        let Some(blocked) = tasks::Entity::find_by_id(dependency.task_id).filter(tasks::Column::DeletedAt.is_null()).one(conn).await? else {
            continue;
        };
        // 还有别的没完成的前置 ⇒ 还没轮到它
        if has_unfinished_blocker(conn, blocked.id).await? {
            continue;
        }
        // 没负责人就没人可叫
        let Some(assignee_id) = blocked.assignee_id else { continue };
        // 还没到开始时间 ⇒ 先不发。「可以开工」= 前置全清 **且** 开始时间已到，
        // 到点后由 `scan_start_due` 补发（见那里的说明）。
        if blocked.start_at.is_some_and(|start| start > Utc::now()) {
            continue;
        }
        let summary = format!("{}：{}「{}」的前置已清，可以开工了", cause.phrase(&actor_name, trigger), blocked.task_key, blocked.title);
        notification_service::notify(conn, &[assignee_id], actor, &actor_name, &blocked, &project.project_key, notification_service::KIND_UNBLOCKED, summary).await?;
    }
    Ok(())
}

/// 前置**回退**（离开「完成类」）⇒ 被它阻塞、且**尚未完工**的任务，通知其负责人（与 `notify_unblocked` 对称的反向信号）。
///
/// 对称但不是镜像：
/// - **没有**「最后一个」判定 —— 解除要等全部前置清完才轮得到；回退一发生影响就成立，有多少发多少；
/// - 下游**自己也已完工/取消**的跳过 —— 不是在制品，回退不影响它，发了是噪声；
/// - 触发面严格对称：只有 `done → 非 done` 算回退。`canceled` 的前置**从未**放行过后置
///   （见 `notify_unblocked` 说明），所以 `canceled → active` 不改变阻塞语义，不发。
async fn notify_reblocked<C>(db: &DatabaseConnection, conn: &C, actor: &CurrentUser, trigger: &tasks::Model, new_status_name: &str) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let dependents = task_dependencies::Entity::find().filter(task_dependencies::Column::DependsOnTaskId.eq(trigger.id)).all(conn).await?;
    if dependents.is_empty() {
        return Ok(());
    }
    let actor_name = actor_display_name(db, actor.user_id).await?;
    let project = projects::Entity::find_by_id(trigger.project_id).one(db).await?.ok_or(TaskError::NotFound)?;
    for dependency in dependents {
        let Some(blocked) = tasks::Entity::find_by_id(dependency.task_id).filter(tasks::Column::DeletedAt.is_null()).one(conn).await? else {
            continue;
        };
        // 下游已完工/已取消 ⇒ 不是在制品，不受影响
        let blocked_category = project_statuses::Entity::find_by_id(blocked.status_id).one(conn).await?.map(|status| status.category);
        if blocked_category.as_deref().is_some_and(|category| category == "done" || category == "canceled") {
            continue;
        }
        // 没负责人就没人可叫
        let Some(assignee_id) = blocked.assignee_id else { continue };
        let summary = format!(
            "{actor_name} 将前置任务 {}「{}」回退到「{new_status_name}」：{}「{}」的产出依据可能变化，请关注",
            trigger.task_key, trigger.title, blocked.task_key, blocked.title
        );
        notification_service::notify(conn, &[assignee_id], actor, &actor_name, &blocked, &project.project_key, notification_service::KIND_REBLOCKED, summary).await?;
    }
    Ok(())
}

/// 「开始时间到」补发的回溯窗口（天）。更早到点的要么已发过，要么早被
/// `notify_unblocked` 覆盖；限定窗口只为让候选集不随运行时间无限增长。
const START_DUE_LOOKBACK_DAYS: i64 = 7;

/// 任务「开始时间到了」补发（agent 排期）。
///
/// 「可以开工」的完整判据是 **前置全清 且 开始时间已到**：
/// - 前置清空那一刻若已过开始时间 ⇒ `notify_unblocked` 当场就发；
/// - 若当时还没到 ⇒ 它跳过，由这里在时间到点后补发一次。
///
/// ⚠️ 只处理**前置已清**的任务：前置没清的，等它清了自然会走 `notify_unblocked`。
/// ⚠️ 去重靠「这条任务是否已有 `unblocked` 通知」—— 不新增列、也不写假告警。
pub async fn scan_start_due(db: &DatabaseConnection) -> Result<usize, TaskError> {
    let now = Utc::now();
    let since = now - chrono::Duration::days(START_DUE_LOOKBACK_DAYS);
    let rows = tasks::Entity::find()
        .filter(tasks::Column::DeletedAt.is_null())
        .filter(tasks::Column::StartAt.is_not_null())
        .filter(tasks::Column::StartAt.lte(now))
        .filter(tasks::Column::StartAt.gte(since))
        .all(db)
        .await?;

    let mut fired = 0usize;
    for task in rows {
        let Some(assignee_id) = task.assignee_id else { continue };
        if has_unfinished_blocker(db, task.id).await? {
            continue;
        }
        if already_unblocked_notified(db, &task.task_key).await? {
            continue;
        }
        let Some(project) = projects::Entity::find_by_id(task.project_id).one(db).await? else {
            continue;
        };
        let summary = format!("{}「{}」的开始时间已到，可以开工了", task.task_key, task.title);
        notification_service::notify_as(
            db,
            &[assignee_id],
            Uuid::nil(),
            notification_service::SYSTEM_ACTOR_NAME,
            &task,
            &project.project_key,
            notification_service::KIND_UNBLOCKED,
            summary,
        )
        .await?;
        fired += 1;
    }
    Ok(fired)
}

/// 这条任务是否已经发过「可以开工」通知（`unblocked`）。
async fn already_unblocked_notified(db: &DatabaseConnection, task_key: &str) -> Result<bool, TaskError> {
    Ok(notifications::Entity::find()
        .filter(notifications::Column::TaskKey.eq(task_key))
        .filter(notifications::Column::Type.eq(notification_service::KIND_UNBLOCKED))
        .one(db)
        .await?
        .is_some())
}

/// 这条任务还有没有「未完成」的前置（`task_dependencies.task_id = 它`）。
/// 前置被软删 ⇒ 不再阻塞。
async fn has_unfinished_blocker<C: ConnectionTrait>(conn: &C, task_id: Uuid) -> Result<bool, TaskError> {
    let dependencies = task_dependencies::Entity::find().filter(task_dependencies::Column::TaskId.eq(task_id)).all(conn).await?;
    if dependencies.is_empty() {
        return Ok(false);
    }
    let done_status_ids: Vec<Uuid> = project_statuses::Entity::find()
        .filter(project_statuses::Column::Category.eq("done"))
        .all(conn)
        .await?
        .into_iter()
        .map(|status| status.id)
        .collect();
    for dependency in dependencies {
        let Some(blocker) = tasks::Entity::find_by_id(dependency.depends_on_task_id).filter(tasks::Column::DeletedAt.is_null()).one(conn).await? else {
            continue;
        };
        if !done_status_ids.contains(&blocker.status_id) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 里程碑合法性:存在、未删除且属于当前项目。
async fn validate_milestone<C>(conn: &C, project_id: Uuid, milestone_id: Uuid) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let found = milestones::Entity::find_by_id(milestone_id)
        .filter(milestones::Column::ProjectId.eq(project_id))
        .filter(milestones::Column::DeletedAt.is_null())
        .one(conn)
        .await?;
    if found.is_none() {
        return Err(TaskError::InvalidInput("里程碑不存在或不属于当前项目".to_owned()));
    }
    Ok(())
}

/// 周期关联合法性:存在、未删除且属于当前项目;已关闭周期只拒绝新增关联,
/// 已关联的保留(整组替换的载荷会带回既有已关闭周期)。
/// 校验周期是否存在、属于本项目、且未关闭。批量建任务前用它做全量预检
/// （`decomposition::confirm` 就是调用方），避免建到一半才炸。
pub(crate) async fn validate_period_ids<C>(conn: &C, project_id: Uuid, existing: &HashSet<Uuid>, period_ids: &[Uuid]) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let unique: HashSet<Uuid> = period_ids.iter().cloned().collect();
    if unique.is_empty() {
        return Ok(());
    }
    let expected = unique.len();
    let found = periods::Entity::find()
        .filter(periods::Column::ProjectId.eq(project_id))
        .filter(periods::Column::DeletedAt.is_null())
        .filter(periods::Column::Id.is_in(unique))
        .all(conn)
        .await?;
    if found.len() != expected {
        return Err(TaskError::InvalidInput("周期不存在或不属于当前项目".to_owned()));
    }
    if let Some(period) = found.iter().find(|period| period.status == "closed" && !existing.contains(&period.id)) {
        return Err(TaskError::InvalidInput(format!("周期「{}」已关闭，不能关联新任务", period.name)));
    }
    Ok(())
}

/// 任务周期关联整组替换:diff 增删,保留既有行的 created_at 与顺延标记,无变化不产生写入。
/// target 携带顺延标记(子任务镜像主任务足迹时沿用),显式整组替换的新关联不带标记。
async fn apply_task_periods<C>(conn: &C, task_id: Uuid, target: &HashMap<Uuid, Option<DateTime<Utc>>>, now: DateTime<Utc>) -> Result<bool, TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let existing: HashSet<Uuid> = task_periods::Entity::find()
        .filter(task_periods::Column::TaskId.eq(task_id))
        .all(conn)
        .await?
        .into_iter()
        .map(|link| link.period_id)
        .collect();
    let target_ids: HashSet<Uuid> = target.keys().copied().collect();
    let to_add: Vec<Uuid> = target_ids.difference(&existing).cloned().collect();
    let to_remove: Vec<Uuid> = existing.difference(&target_ids).cloned().collect();
    if to_add.is_empty() && to_remove.is_empty() {
        return Ok(false);
    }
    if !to_remove.is_empty() {
        task_periods::Entity::delete_many()
            .filter(task_periods::Column::TaskId.eq(task_id))
            .filter(task_periods::Column::PeriodId.is_in(to_remove))
            .exec(conn)
            .await?;
    }
    if !to_add.is_empty() {
        let rows: Vec<task_periods::ActiveModel> = to_add
            .iter()
            .map(|period_id| task_periods::ActiveModel {
                task_id: Set(task_id),
                period_id: Set(*period_id),
                created_at: Set(now),
                deferred_at: Set(target.get(period_id).copied().flatten()),
            })
            .collect();
        task_periods::Entity::insert_many(rows).exec(conn).await?;
    }
    Ok(true)
}

/// 显式整组替换(请求载荷路径),新关联不带顺延标记。
async fn set_task_periods<C>(conn: &C, task_id: Uuid, period_ids: &[Uuid], now: DateTime<Utc>) -> Result<bool, TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let target: HashMap<Uuid, Option<DateTime<Utc>>> = period_ids.iter().map(|id| (*id, None)).collect();
    apply_task_periods(conn, task_id, &target, now).await
}

/// 把主任务当前周期关联(含顺延标记)整组镜像到其全部未删除子任务。
async fn cascade_task_periods<C>(conn: &C, parent_task_id: Uuid, now: DateTime<Utc>) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let target: HashMap<Uuid, Option<DateTime<Utc>>> = task_periods::Entity::find()
        .filter(task_periods::Column::TaskId.eq(parent_task_id))
        .all(conn)
        .await?
        .into_iter()
        .map(|link| (link.period_id, link.deferred_at))
        .collect();
    let subtask_ids: Vec<Uuid> = tasks::Entity::find()
        .filter(tasks::Column::ParentTaskId.eq(parent_task_id))
        .filter(tasks::Column::DeletedAt.is_null())
        .all(conn)
        .await?
        .into_iter()
        .map(|subtask| subtask.id)
        .collect();
    for subtask_id in subtask_ids {
        apply_task_periods(conn, subtask_id, &target, now).await?;
    }
    Ok(())
}

/// 负责人/评审人合法性:存在、未停用、且按其真实系统角色可读该项目。
async fn validate_task_user(db: &DatabaseConnection, project_id: Uuid, user_id: Uuid, field: &str) -> Result<(), TaskError> {
    let user = users::Entity::find_by_id(user_id).one(db).await?.ok_or_else(|| TaskError::InvalidInput(format!("{field}不存在")))?;
    if !user.is_active {
        return Err(TaskError::InvalidInput(format!("{field}已被停用")));
    }
    let as_current = CurrentUser {
        user_id: user.id,
        account: user.account,
        system_role: match user.system_role.as_str() {
            "super_admin" => SystemRole::SuperAdmin,
            _ => SystemRole::User,
        },
        user_type: UserType::from_str(&user.user_type),
        api_key_id: None,
        api_key_require_approval: false,
        request_source: crate::http::extractors::RequestSource::System,
        audit_ctx: None,
    };
    if !user_can_read_project(db, &as_current, project_id).await? {
        return Err(TaskError::InvalidInput(format!("{field}没有当前项目的访问权限")));
    }
    Ok(())
}

/// 根据任务与用户的关联关系确定 task_relation 维度字符串 (匹配规则用)。
fn determine_task_relation(task: &tasks::Model, user_id: Uuid) -> Option<&'static str> {
    if task.reviewer_id == Some(user_id) {
        return Some("reviewer");
    }
    if task.assignee_id == Some(user_id) {
        return Some("assignee");
    }
    if task.reporter_id == user_id {
        return Some("reporter");
    }
    None
}

/// 交接单门槛是否为本次流转启用（流转规则 `require_handover` 的**存在性开关**查询）。
///
/// 设计上这类规则不参与 `resolve_transition_rule` 的优先级竞争（那边查询时直接排除）：
/// 单条最高优先级命中的线性模型表达不了「放行但附带校验」——若参与竞争，物化的通配规则
/// 要么压过 block（把「负责人禁止直接结任务」「未授权角色禁止进评审」变成放行），要么压不过
/// manager/reviewer 的 allow（他们变成免单，改变既有行为）。所以规则引擎照常判定 allow/block，
/// 交接单校验只看「是否存在匹配方向 + 角色/关系维度的 require_handover 规则」：
///   - 物化默认（角色/关系 NULL 通配）= 所有人进出「评审中」都查，与硬编码时代行为一致；
///   - 项目删掉通配规则、只配 role=member 的规则 = 只有成员被查（正向指定，而非豁免语法）。
///
/// `entering`: true=进「评审中」（要求规则 to_category='review' 且来源端不是 review），
///             false=出「评审中」（要求 from_category='review' 且目标端不是 review）。
/// 两端排除 review 使「评审类内部换列」永不触发（与硬编码时代的 entering/leaving 语义一致），
/// 也让物化的进/出两条规则不会互相误命中。
async fn handover_gate_required(db: &DatabaseConnection, project_id: Uuid, entering: bool, project_role: &str, task_relation: Option<&str>, task_type: &str) -> Result<bool, TaskError> {
    use project_transition_rules::Column as P;

    let mut condition = Condition::all()
        .add(P::ProjectId.eq(project_id))
        .add(P::Action.eq("require_handover"))
        .add(Condition::any().add(P::ProjectRole.is_null()).add(P::ProjectRole.eq(project_role)));
    condition = if entering {
        condition
            .add(P::ToCategory.eq("review"))
            .add(Condition::any().add(P::FromCategory.is_null()).add(P::FromCategory.ne("review")))
    } else {
        condition
            .add(P::FromCategory.eq("review"))
            .add(Condition::any().add(P::ToCategory.is_null()).add(P::ToCategory.ne("review")))
    };
    condition = match task_relation {
        Some(rel) => condition.add(Condition::any().add(P::TaskRelation.is_null()).add(P::TaskRelation.eq(rel))),
        None => condition.add(P::TaskRelation.is_null()),
    };

    // 适用类型收窄：规则行 task_types 为 NULL = 全部类型（历史行为）；
    // 非 NULL 时仅命中的 task_type 触发门槛（交付型任务才要「交付-验收」，bug/chore 等可豁免）。
    // 规则行极少（每项目至多几条 require_handover），取出内存判断比 JSONB/数组 SQL 直白。
    let rules = project_transition_rules::Entity::find().filter(condition).all(db).await?;
    Ok(rules.iter().any(|r| match &r.task_types {
        None => true,
        Some(types) => types.iter().any(|t| t == task_type),
    }))
}

/// 子任务门槛是否被本次流转**豁免**（流转规则 `allow_incomplete_subtasks` 的**存在性开关**查询）。
///
/// 默认行为：主任务进「评审中」时，所有未取消子任务必须已完成（子任务是执行分解，没做完就没有交付物）。
/// 项目可在流转规则里加一条 `action='allow_incomplete_subtasks'`（to_category='review'）来关闭这个门槛 ——
/// 适合研究型/探索型任务「核心交付物已完成，部分子任务后续补充」的场景。
///
/// 与 `handover_gate_required` 同型：存在性开关，不参与 `resolve_transition_rule` 的 allow/block 优先级竞争。
/// 只查「进评审」方向（to='review'），出评审没有子任务门槛的概念。
async fn subtask_gate_exempt(db: &DatabaseConnection, project_id: Uuid, project_role: &str, task_relation: Option<&str>) -> Result<bool, TaskError> {
    use project_transition_rules::Column as P;

    let mut condition = Condition::all()
        .add(P::ProjectId.eq(project_id))
        .add(P::Action.eq("allow_incomplete_subtasks"))
        .add(P::ToCategory.eq("review"))
        .add(Condition::any().add(P::FromCategory.is_null()).add(P::FromCategory.ne("review")))
        .add(Condition::any().add(P::ProjectRole.is_null()).add(P::ProjectRole.eq(project_role)));
    condition = match task_relation {
        Some(rel) => condition.add(Condition::any().add(P::TaskRelation.is_null()).add(P::TaskRelation.eq(rel))),
        None => condition.add(P::TaskRelation.is_null()),
    };

    Ok(project_transition_rules::Entity::find().filter(condition).count(db).await? > 0)
}

/// 在 `project_transition_rules` 表中按五维度 (project_id, from_category, to_category, project_role, task_relation)
/// 匹配规则;维度为 NULL 时视为通配。按 priority DESC 取第一条,找不到规则则视为 Forbidden。
///
/// `from_category` 传 None 时只匹配 from_category IS NULL 的规则(用于"从无到有"的创建场景);
/// 传 Some(cat) 时同时匹配 IS NULL 或等于 cat 的规则。
async fn resolve_transition_rule(
    db: &DatabaseConnection,
    project_id: Uuid,
    from_category: Option<&str>,
    to_category: &str,
    project_role: &str,
    task_relation: Option<&str>,
) -> Result<project_transition_rules::Model, TaskError> {
    use project_transition_rules::Column as P;

    let mut condition = Condition::all()
        .add(P::ProjectId.eq(project_id))
        // require_handover / allow_incomplete_subtasks 规则是「存在性开关」（分别由
        // handover_gate_required / subtask_gate_exempt 单独查询），不参与 allow/block 的
        // 优先级竞争——否则物化的开关规则可能压过 block 规则，把本该拦截的流转误判为放行。
        .add(P::Action.ne("require_handover"))
        .add(P::Action.ne("allow_incomplete_subtasks"))
        .add(match from_category {
            Some(cat) => Condition::any().add(P::FromCategory.is_null()).add(P::FromCategory.eq(cat)),
            None => Condition::any().add(P::FromCategory.is_null()),
        })
        .add(Condition::any().add(P::ToCategory.is_null()).add(P::ToCategory.eq(to_category)))
        .add(Condition::any().add(P::ProjectRole.is_null()).add(P::ProjectRole.eq(project_role)));

    condition = match task_relation {
        Some(rel) => condition.add(Condition::any().add(P::TaskRelation.is_null()).add(P::TaskRelation.eq(rel))),
        None => condition.add(P::TaskRelation.is_null()),
    };

    let rule = project_transition_rules::Entity::find()
        .filter(condition)
        .order_by_desc(P::Priority)
        .one(db)
        .await?
        .ok_or_else(|| TaskError::ForbiddenAction("项目未配置任何流转规则,创建与流转操作均会被拦截。请联系项目管理员先配置流转规则;不要以相同参数重试。".to_owned()))?;

    Ok(rule)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn write_task_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    task: &tasks::Model,
    action: &str,
    summary: String,
    diff: serde_json::Value,
    snapshot: Option<serde_json::Value>,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), TaskError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "task",
            action: action.to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: if task.parent_task_id.is_some() { "subtask" } else { "task" }.to_owned(),
            target_id: Some(task.id),
            summary,
            diff: Some(diff),
            snapshot,
            output_snapshot,
            result: None,
        },
    )
    .await?;
    Ok(())
}

/// docs/21 D6：非负责人（且非评审人、非 Manager+）改动「负责人字段 / 状态」时，
/// 照常执行，但额外留一条越界审计（不阻断）。返回 true 表示应当留痕。
fn is_out_of_scope_override(role: EffectiveProjectRole, task: &tasks::Model, actor_id: Uuid) -> bool {
    // Manager+ / 超管：改派与流转属于正常管理动作，豁免。
    if role.can_manage_project() {
        return false;
    }
    // 本人即负责人或评审人：职责内，豁免。
    task.assignee_id != Some(actor_id) && task.reviewer_id != Some(actor_id)
}

/// docs/21 D6 越界留痕：独立一行 operation_logs（action=override_assignee / override_status）。
/// result 保持 success —— 操作确实执行成功，仍应参与风险求值（risk.rs 只跳过 blocked）。
async fn write_override_log<C: ConnectionTrait + Send + Sync>(conn: &C, actor: &CurrentUser, task: &tasks::Model, kind: &str, diff: serde_json::Value) -> Result<(), TaskError> {
    let what = if kind == "assignee" { "改派负责人" } else { "变更状态" };
    write_task_log(
        conn,
        actor,
        task,
        &format!("override_{kind}"),
        format!("越界操作：非负责人{what}（{}，仅留痕不阻断）", task.task_key),
        diff,
        None,
        None,
    )
    .await
}

/// L-6.4: 流转规则拒绝也留痕 (result='blocked')。
/// 规则校验都在业务事务之前, 直接用 db 连接写入; 调用方 `let _ = ...` 火后即忘,
/// 写日志失败不影响拒绝本身。summary 记录拒绝原因原文, diff/snapshot 为空。
async fn write_blocked_log(db: &DatabaseConnection, actor: &CurrentUser, action: &str, project_id: Option<Uuid>, task_id: Option<Uuid>, reason: String) -> Result<(), sea_orm::DbErr> {
    crate::modules::audit::writer::insert(
        db,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "task",
            action: action.to_owned(),
            project_id,
            task_id,
            target_type: "task".to_owned(),
            target_id: task_id,
            summary: reason,
            diff: None,
            snapshot: None,
            output_snapshot: None,
            result: Some("blocked"),
        },
    )
    .await?;
    Ok(())
}

/// 规则闸门上下文: 留痕所需的操作者与归属信息。
struct RuleGateCtx<'a> {
    db: &'a DatabaseConnection,
    actor: &'a CurrentUser,
    /// blocked 日志的 action: create / transition / move
    action: &'a str,
    project_id: Uuid,
    task_id: Option<Uuid>,
}

/// 规则闸门统一处理: 汇总 resolve 结果与 action 匹配, 任何 ForbiddenAction
/// (含"未配置规则") 先写 result='blocked' 日志再返回。
/// `block_msg` 由各调用点按既有文案提供, 保证错误消息原文不变。
async fn gate_transition_rule(
    ctx: &RuleGateCtx<'_>,
    resolved: Result<project_transition_rules::Model, TaskError>,
    block_msg: impl FnOnce(&project_transition_rules::Model) -> String,
) -> Result<project_transition_rules::Model, TaskError> {
    let outcome = resolved.and_then(|rule| match rule.action.as_str() {
        "allow" => Ok(rule),
        // require_approval 是历史占位动作（"完成回退需审批"开关已下线，审批流从未实现），
        // 存量规则按 block 处理: 能配出来的等价语义本来就该用 block + manager allow 表达。
        "block" | "require_approval" => Err(TaskError::ForbiddenAction(block_msg(&rule))),
        other => Err(TaskError::ForbiddenAction(format!("未知规则动作: {}。请联系管理员检查该项目的流转规则配置。", other))),
    });
    if let Err(TaskError::ForbiddenAction(reason)) = &outcome {
        let _ = write_blocked_log(ctx.db, ctx.actor, ctx.action, Some(ctx.project_id), ctx.task_id, reason.clone()).await;
    }
    outcome
}

/// 评审人门槛：进「评审中」（流转 / 看板拖拽 / 创建即落评审列）必须已指定评审人，
/// 否则任务会卡在评审无人接单。与 `gate_handover`（仅主任务的交接收据）相互独立——
/// 评审人门槛对主任务与子任务一视同仁。
fn ensure_reviewer_before_review(task: &tasks::Model) -> Result<(), TaskError> {
    if task.reviewer_id.is_none() {
        return Err(TaskError::ForbiddenAction("请先为任务指定评审人，再流转到「评审中」".to_owned()));
    }
    Ok(())
}

/// 主任务的「未取消子任务」是否已**全部完成**（`canceled` 不算未完成，不阻塞）。
/// 一条聚合 SQL：还存在任何未删除、状态类别不在 `done`/`canceled` 的子任务 ⇒ false。
async fn parent_all_subtasks_done<C>(conn: &C, parent_id: Uuid) -> Result<bool, TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    #[derive(Debug, FromQueryResult)]
    #[allow(dead_code)] // 只用来判「有没有未完成子任务」, 字段值本身不读
    struct PendingSubtask {
        id: Uuid,
    }
    let rows = PendingSubtask::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT t.id AS id FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id \
         WHERE t.parent_task_id = $1 AND t.deleted_at IS NULL AND ps.category NOT IN ('done','canceled') LIMIT 1",
        [parent_id.into()],
    ))
    .all(conn)
    .await?;
    Ok(rows.is_empty())
}

/// 子任务进入「完成类」后检查：主任务的未取消子任务是否已全部完成。
/// 是则给**主任务负责人**发一条「可推进评审」提醒（`KIND_PARENT_READY`）——
/// 这是 agentd 自动填交接单、流转主任务进评审的触发源（agent_channel 白名单已含本 kind）。
///
/// ⚠️ 去重：同主任务已发过本 kind 就不再发（负责人停在原地反复翻子任务状态不会连环打扰）。
/// ⚠️ 通知**不排除操作者本人**（`notify_parent_ready` 待办提醒语义）：负责人自己完成最后一个
///    子任务（自建自干）也要被叫起来，否则 agentd 永远不触发。
async fn notify_parent_ready_if_all_done<C>(db: &DatabaseConnection, conn: &C, current_user: &CurrentUser, subtask: &tasks::Model) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    let Some(parent_id) = subtask.parent_task_id else { return Ok(()) };
    if !parent_all_subtasks_done(conn, parent_id).await? {
        return Ok(());
    }
    let parent = tasks::Entity::find_by_id(parent_id)
        .filter(tasks::Column::DeletedAt.is_null())
        .one(conn)
        .await?
        .ok_or(TaskError::NotFound)?;
    // 同主任务已提醒过（曾全部完成过一次）就不再提醒。
    let already = notifications::Entity::find()
        .filter(notifications::Column::TaskKey.eq(parent.task_key.clone()))
        .filter(notifications::Column::Type.eq(notification_service::KIND_PARENT_READY))
        .count(conn)
        .await?;
    if already > 0 {
        return Ok(());
    }
    // 接收人 = 主任务负责人；负责人为空时退回创建人（拆分者）。
    let Some(recipient_id) = parent.assignee_id.or(Some(parent.reporter_id)) else { return Ok(()) };
    let project = projects::Entity::find_by_id(parent.project_id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(conn)
        .await?
        .ok_or(TaskError::NotFound)?;
    let actor_name = actor_display_name(db, current_user.user_id).await?;
    let summary = format!(
        "{actor_name} 完成了子任务 {}「{}」—— 主任务 {}「{}」的子任务已全部完成，请填写交接单并推进评审",
        subtask.task_key, subtask.title, parent.task_key, parent.title
    );
    notification_service::notify_parent_ready(conn, recipient_id, &actor_name, &parent, &project.project_key, summary).await?;
    Ok(())
}

/// 交接单门槛（任务流转业务规则）：主任务进 / 出「评审中」必须单据填齐。
/// 交接单校验:进/出「评审中」时检查本轮交接单的交付/评审小节。
/// 被拦时直接返回 403 错误消息(前端会弹 handoff 弹窗引导),不写活动日志 ——
/// 这是用户自己漏填业务字段,不是权限/规则层面的拦截,写日志只是噪音。
async fn gate_handover(db: &DatabaseConnection, _actor: &CurrentUser, _action: &str, task: &tasks::Model, entering: bool) -> Result<(), TaskError> {
    // 子任务不走这套（交付-评审只用于主任务，见 handovers::service 模块注释）。
    if task.parent_task_id.is_some() {
        return Ok(());
    }
    let outcome = if entering {
        handover_service::ensure_can_enter_review(db, task).await
    } else {
        handover_service::ensure_can_leave_review(db, task).await
    };
    match outcome {
        Ok(()) => Ok(()),
        Err(HandoverError::InvalidInput(message)) => Err(TaskError::ForbiddenAction(message)),
        Err(error) => Err(map_handover_error(error)),
    }
}

/// 子任务门槛（仅主任务）：进「评审中」时未取消子任务必须全部完成，被拦时留 blocked 日志。
/// 项目可在「设置 → 流转规则」用「允许子任务未完成时进评审」开关关闭；
/// 关闭后主任务可直接进评审（适合研究型/探索型任务）。
/// 与交接单门槛不同：这是阶段门规则层面的拦截（对齐规则引擎的 block 留痕），
/// 管理者能在审计里看到「谁在第几道门前被拦过」，而不是只有当事人收到一次 403。
async fn gate_subtasks_done(db: &DatabaseConnection, actor: &CurrentUser, action: &str, task: &tasks::Model, project_role: &str, relation: Option<&'static str>) -> Result<(), TaskError> {
    if task.parent_task_id.is_some() {
        return Ok(());
    }
    if subtask_gate_exempt(db, task.project_id, project_role, relation).await? || parent_all_subtasks_done(db, task.id).await? {
        return Ok(());
    }
    let reason = "还有子任务未完成，请先完成或取消所有子任务，再进入「评审中」".to_owned();
    let _ = write_blocked_log(db, actor, action, Some(task.project_id), Some(task.id), reason.clone()).await;
    Err(TaskError::ForbiddenAction(reason))
}

/// 出「评审中」后把本轮结论写回交接单（`approved` = 去了完成列）；子任务跳过。
async fn mark_reviewed_handover(txn: &sea_orm::DatabaseTransaction, task: &tasks::Model, approved: bool) -> Result<(), TaskError> {
    if task.parent_task_id.is_some() {
        return Ok(());
    }
    handover_service::mark_reviewed(txn, task.id, approved).await.map_err(map_handover_error)
}

fn map_handover_error(error: HandoverError) -> TaskError {
    match error {
        HandoverError::NotFound => TaskError::NotFound,
        HandoverError::Forbidden => TaskError::Forbidden,
        HandoverError::InvalidInput(message) => TaskError::ForbiddenAction(message),
        HandoverError::Database(error) => TaskError::Database(error),
    }
}

fn required_title(title: String) -> Result<String, TaskError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(TaskError::InvalidInput("任务标题不能为空".to_owned()));
    }
    if title.chars().count() > 240 {
        return Err(TaskError::InvalidInput("任务标题不能超过 240 个字符".to_owned()));
    }
    Ok(title.to_owned())
}

fn validate_task_schedule(start_at: Option<DateTime<Utc>>, due_at: Option<DateTime<Utc>>) -> Result<(), TaskError> {
    if let (Some(start_at), Some(due_at)) = (start_at, due_at)
        && start_at > due_at
    {
        return Err(TaskError::InvalidInput("开始时间不能晚于结束时间".to_owned()));
    }
    Ok(())
}

fn normalize_task_type(task_type: Option<String>) -> Result<String, TaskError> {
    let task_type = task_type.unwrap_or_else(|| "feature".to_owned());
    match task_type.as_str() {
        "feature" | "bug" | "design" | "revert" | "improvement" | "refactor" | "docs" | "chore" => Ok(task_type),
        _ => Err(TaskError::InvalidInput("task_type 必须是 feature/bug/design/revert/improvement/refactor/docs/chore".to_owned())),
    }
}

/// 关闭结论合法值：与状态正交（Jira Resolution / GitHub close-as-not-planned 同款范式）。
/// fixed=已修复 / deferred=暂缓 / wontfix=不予修复 / duplicate=重复 / unreproducible=无法复现。
fn validate_resolution(value: String) -> Result<String, TaskError> {
    match value.as_str() {
        "fixed" | "deferred" | "wontfix" | "duplicate" | "unreproducible" => Ok(value),
        _ => Err(TaskError::InvalidInput("resolution 必须是 fixed/deferred/wontfix/duplicate/unreproducible".to_owned())),
    }
}

/// 状态流转时的关闭结论维护（transition / move_task 共用）：
/// - bug 落到完成列 ⇒ 必须有结论：请求值 ?? 原值，都没有就拒。
///   不给默认值：默认值会让「主动选了已修」和「根本不知道要选」长得一模一样，
///   resolution 分布随即失去意义。
/// - 离开完成列 ⇒ 置 NULL（保证「resolution 非空 ⇒ 在完成列」）。
fn apply_resolution_on_transition(active: &mut tasks::ActiveModel, task: &tasks::Model, target_category: &str, requested: Option<String>) -> Result<(), TaskError> {
    if target_category == "done" && task.task_type == "bug" {
        match requested.or_else(|| task.resolution.clone()) {
            Some(value) => active.resolution = Set(Some(value)),
            None => {
                return Err(TaskError::InvalidInput(
                    "关闭缺陷必须给出关闭结论: fixed=已修复, deferred=暂缓, wontfix=不修, duplicate=重复, unreproducible=无法复现"
                        .to_owned(),
                ));
            }
        }
    } else if target_category != "done" && task.resolution.is_some() {
        active.resolution = Set(None);
    }
    Ok(())
}

fn normalize_priority(priority: Option<String>) -> Result<String, TaskError> {
    let priority = priority.unwrap_or_else(|| "medium".to_owned());
    match priority.as_str() {
        "urgent" | "high" | "medium" | "low" | "none" => Ok(priority),
        _ => Err(TaskError::InvalidInput("priority 必须是 urgent/high/medium/low/none".to_owned())),
    }
}

/// 预估工时校验:必须为正数,上限 10000h 防误输入。
fn validate_estimated_hours(hours: Decimal) -> Result<(), TaskError> {
    if hours <= Decimal::ZERO || hours > Decimal::from(10000) {
        return Err(TaskError::InvalidInput("预估工时必须大于 0 且不超过 10000 小时".to_owned()));
    }
    Ok(())
}

/// 完成时汇报的实际工时校验:与预估同上限(完成记录是总投入,不受单日 24h 限制)。
fn validate_actual_hours(hours: Decimal) -> Result<(), TaskError> {
    if hours <= Decimal::ZERO || hours > Decimal::from(10000) {
        return Err(TaskError::InvalidInput("实际工时必须大于 0 且不超过 10000 小时".to_owned()));
    }
    Ok(())
}

/// 任务进入完成类状态时自动落账工时(与流转同一事务):
/// 工时取 调用方汇报的实际工时 → 任务预估工时,两者都无则跳过(不编造数据);
/// 预估兜底只在账面还没有任何工时记录时发生(防止重开再完成重复记预估),
/// 显式汇报 actual_hours 则总是登记(agent 追加投入可信)。
///
/// 来源与归属:
/// - 显式汇报 = `manual`(人给的数)；按预估兜底 = `auto`(计划值,不是事实)。
///   两者在 work_logs.source 上分开,报表才能不把预估当实际求和。
/// - 预估兜底记给**任务负责人**而非当前操作者:完成列的流转通常由评审人触发,
///   按操作者记会把工时记到评审人头上。无负责人时才退回操作者。
async fn auto_log_completion_work(txn: &sea_orm::DatabaseTransaction, current_user: &CurrentUser, task: &tasks::Model, actual_hours: Option<Decimal>, note: Option<&str>) -> Result<(), TaskError> {
    let hours = match actual_hours.or(task.estimated_hours) {
        Some(hours) => hours,
        None => return Ok(()),
    };
    if actual_hours.is_none() {
        let already_logged = work_logs::Entity::find()
            .filter(work_logs::Column::TaskId.eq(task.id))
            .filter(work_logs::Column::DeletedAt.is_null())
            .one(txn)
            .await?;
        if already_logged.is_some() {
            return Ok(());
        }
    }
    let now = Utc::now();
    let description = note
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("完成任务 {} 自动登记", task.task_key));
    let source = if actual_hours.is_some() {
        work_logs::SOURCE_MANUAL
    } else {
        work_logs::SOURCE_AUTO
    };
    let recorder = if actual_hours.is_some() {
        current_user.user_id
    } else {
        task.assignee_id.unwrap_or(current_user.user_id)
    };
    let work_log = work_logs::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(task.project_id),
        task_id: Set(Some(task.id)),
        user_id: Set(recorder),
        work_date: Set(now.date_naive()),
        hours: Set(hours),
        source: Set(source.to_owned()),
        description: Set(Some(description.clone())),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(txn)
    .await?;
    crate::modules::audit::writer::insert(
        txn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "work_log",
            action: "work_log_created".to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: "work_log".to_owned(),
            target_id: Some(work_log.id),
            summary: format!("登记工时 {}h ({})", hours, now.date_naive()),
            diff: Some(json!({ "work_date": now.date_naive(), "hours": hours, "task_id": task.id, "description": description, "auto": true })),
            snapshot: None,
            output_snapshot: serde_json::to_value(&work_log).ok(),
            result: None,
        },
    )
    .await?;
    Ok(())
}

impl From<tasks::Model> for TaskView {
    fn from(value: tasks::Model) -> Self {
        Self {
            id: value.id,
            task_key: value.task_key,
            project_id: value.project_id,
            parent_task_id: value.parent_task_id,
            task_number: value.task_number,
            title: value.title,
            description: value.description,
            priority: value.priority,
            task_type: value.task_type,
            resolution: value.resolution,
            status_id: value.status_id,
            position: value.position,
            assignee_id: value.assignee_id,
            assignee_name: None,
            reviewer_id: value.reviewer_id,
            reviewer_name: None,
            reporter_id: value.reporter_id,
            start_at: value.start_at,
            due_at: value.due_at,
            milestone_id: value.milestone_id,
            milestone_name: None,
            estimated_hours: value.estimated_hours,
            labels: Vec::new(),
            periods: Vec::new(),
            subtask_total: 0,
            subtask_done: 0,
            blocked_by_open_count: 0,
            blocks_open_count: 0,
            created_at: value.created_at,
            updated_at: value.updated_at,
            change_receipt: None,
            pending_change: None,
        }
    }
}

// ---------- 标签 ----------

#[derive(Debug, Deserialize)]
pub struct AddLabelRequest {
    pub name: String,
}

pub async fn list_project_labels(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<Vec<LabelLite>, TaskError> {
    let project = find_project(db, project_key).await?;
    require_read_role(db, current_user, project.id).await?;
    Ok(labels::Entity::find()
        .filter(labels::Column::ProjectId.eq(project.id))
        .order_by_asc(labels::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(|label| LabelLite { id: label.id, name: label.name })
        .collect())
}

/// 打标签:项目内按名称幂等查找或创建标签,再关联任务(已关联则直接返回)。
pub async fn add_task_label(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: AddLabelRequest) -> Result<LabelLite, TaskError> {
    let task = find_task(db, task_key, false).await?;
    require_write_role(db, current_user, task.project_id, "label_added", Some(task.id)).await?;
    ensure_project_open_by_id(db, task.project_id).await?;
    let name = request.name.trim();
    if name.is_empty() {
        return Err(TaskError::InvalidInput("标签名称不能为空".to_owned()));
    }
    if name.chars().count() > 40 {
        return Err(TaskError::InvalidInput("标签名称不能超过 40 个字符".to_owned()));
    }
    let name = name.to_owned();
    let txn = db.begin().await?;
    let label = match labels::Entity::find()
        .filter(labels::Column::ProjectId.eq(task.project_id))
        .filter(labels::Column::Name.eq(&name))
        .one(&txn)
        .await?
    {
        Some(label) => label,
        None => {
            labels::ActiveModel {
                id: Set(Uuid::now_v7()),
                project_id: Set(task.project_id),
                name: Set(name.clone()),
                created_at: Set(Utc::now()),
            }
            .insert(&txn)
            .await?
        }
    };
    let linked = task_labels::Entity::find_by_id((task.id, label.id)).one(&txn).await?;
    if linked.is_none() {
        task_labels::ActiveModel {
            task_id: Set(task.id),
            label_id: Set(label.id),
            created_at: Set(Utc::now()),
        }
        .insert(&txn)
        .await?;
        write_task_log(
            &txn,
            current_user,
            &task,
            "label_added",
            format!("为任务 {} 添加标签 {name}", task.task_key),
            json!({ "label": name }),
            None,
            None,
        )
        .await?;
    }
    txn.commit().await?;
    Ok(LabelLite { id: label.id, name: label.name })
}

/// 解除任务的标签关联;标签本体保留,其他任务仍可继续使用。
pub async fn remove_task_label(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, label_id: Uuid) -> Result<(), TaskError> {
    let task = find_task(db, task_key, false).await?;
    require_write_role(db, current_user, task.project_id, "label_removed", Some(task.id)).await?;
    if task_labels::Entity::find_by_id((task.id, label_id)).one(db).await?.is_none() {
        return Err(TaskError::NotFound);
    }
    let label = labels::Entity::find_by_id(label_id).one(db).await?.ok_or(TaskError::NotFound)?;
    let txn = db.begin().await?;
    task_labels::Entity::delete_by_id((task.id, label_id)).exec(&txn).await?;
    write_task_log(
        &txn,
        current_user,
        &task,
        "label_removed",
        format!("移除任务 {} 的标签 {}", task.task_key, label.name),
        json!({ "label": label.name }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

// ---------- 依赖 ----------

#[derive(Debug, Serialize)]
pub struct TaskRefView {
    pub dependency_id: Uuid,
    pub task_id: Uuid,
    pub task_key: String,
    pub title: String,
    pub status_name: String,
    pub status_category: String,
    pub is_done: bool,
}

#[derive(Debug, Serialize)]
pub struct TaskDependenciesResponse {
    /// 阻塞当前任务的任务。
    pub blocked_by: Vec<TaskRefView>,
    /// 当前任务阻塞的任务。
    pub blocks: Vec<TaskRefView>,
}

#[derive(Debug, Deserialize)]
pub struct AddDependencyRequest {
    pub depends_on_task_key: String,
}

pub async fn list_dependencies(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<TaskDependenciesResponse, TaskError> {
    let task = find_task(db, task_key, false).await?;
    require_read_role(db, current_user, task.project_id).await?;
    let blocked_by_rows = task_dependencies::Entity::find().filter(task_dependencies::Column::TaskId.eq(task.id)).all(db).await?;
    let blocks_rows = task_dependencies::Entity::find().filter(task_dependencies::Column::DependsOnTaskId.eq(task.id)).all(db).await?;
    let mut related_ids: Vec<Uuid> = blocked_by_rows.iter().map(|row| row.depends_on_task_id).collect();
    related_ids.extend(blocks_rows.iter().map(|row| row.task_id));
    let related: HashMap<Uuid, tasks::Model> = if related_ids.is_empty() {
        HashMap::new()
    } else {
        tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(related_ids))
            .filter(tasks::Column::DeletedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|model| (model.id, model))
            .collect()
    };
    let status_ids: HashSet<Uuid> = related.values().map(|model| model.status_id).collect();
    let statuses: HashMap<Uuid, (String, String, bool)> = if status_ids.is_empty() {
        HashMap::new()
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|status| (status.id, (status.name.clone(), status.category.clone(), status.category == "done")))
            .collect()
    };
    let to_view = |dependency_id: Uuid, model: &tasks::Model| {
        let (status_name, status_category, is_done) = statuses.get(&model.status_id).cloned().unwrap_or((String::new(), String::new(), false));
        TaskRefView {
            dependency_id,
            task_id: model.id,
            task_key: model.task_key.clone(),
            title: model.title.clone(),
            status_name,
            status_category,
            is_done,
        }
    };
    Ok(TaskDependenciesResponse {
        blocked_by: blocked_by_rows.iter().filter_map(|row| related.get(&row.depends_on_task_id).map(|m| to_view(row.id, m))).collect(),
        blocks: blocks_rows.iter().filter_map(|row| related.get(&row.task_id).map(|m| to_view(row.id, m))).collect(),
    })
}

/// 新增依赖:仅同项目、禁自依赖与重复,项目内全量边内存 BFS 防环。
pub async fn add_dependency(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: AddDependencyRequest) -> Result<TaskDependenciesResponse, TaskError> {
    let task = find_task(db, task_key, false).await?;
    require_write_role(db, current_user, task.project_id, "dependency_added", Some(task.id)).await?;
    ensure_project_open_by_id(db, task.project_id).await?;
    let depends_on = find_task(db, &request.depends_on_task_key, false).await?;
    if task.id == depends_on.id {
        return Err(TaskError::InvalidInput("任务不能依赖自己".to_owned()));
    }
    if task.project_id != depends_on.project_id {
        return Err(TaskError::InvalidInput("依赖的任务必须属于当前项目".to_owned()));
    }
    let duplicate = task_dependencies::Entity::find()
        .filter(task_dependencies::Column::TaskId.eq(task.id))
        .filter(task_dependencies::Column::DependsOnTaskId.eq(depends_on.id))
        .one(db)
        .await?;
    if duplicate.is_some() {
        return Err(TaskError::Conflict("依赖关系已存在".to_owned()));
    }
    if creates_cycle(db, task.id, depends_on.id).await? {
        return Err(TaskError::Conflict("检测到循环依赖：该任务已(间接)阻塞当前任务".to_owned()));
    }
    let txn = db.begin().await?;
    task_dependencies::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_id: Set(task.id),
        depends_on_task_id: Set(depends_on.id),
        created_by: Set(current_user.user_id),
        created_at: Set(Utc::now()),
    }
    .insert(&txn)
    .await?;
    write_task_log(
        &txn,
        current_user,
        &task,
        "dependency_added",
        format!("为任务 {} 添加依赖 {}", task.task_key, depends_on.task_key),
        json!({ "depends_on_task_key": depends_on.task_key }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    list_dependencies(db, current_user, task_key).await
}

pub async fn remove_dependency(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, dependency_id: Uuid, reason: Option<String>) -> Result<TaskDependenciesResponse, TaskError> {
    let task = find_task(db, task_key, false).await?;
    require_write_role(db, current_user, task.project_id, "dependency_removed", Some(task.id)).await?;
    let dependency = task_dependencies::Entity::find_by_id(dependency_id).one(db).await?.ok_or(TaskError::NotFound)?;
    // 依赖连接两个任务:被阻塞方(task_id)或被依赖方(depends_on_task_id)均可解除,但必须说明原因。
    if dependency.task_id != task.id && dependency.depends_on_task_id != task.id {
        return Err(TaskError::NotFound);
    }
    let reason = reason.map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
    let Some(reason) = reason else {
        return Err(TaskError::InvalidInput("请提供移除依赖的原因".to_owned()));
    };
    let depends_on = tasks::Entity::find_by_id(dependency.depends_on_task_id).one(db).await?.ok_or(TaskError::NotFound)?;
    let txn = db.begin().await?;
    task_dependencies::Entity::delete_by_id(dependency_id).exec(&txn).await?;
    write_task_log(
        &txn,
        current_user,
        &task,
        "dependency_removed",
        format!("移除任务 {} 对 {} 的依赖", task.task_key, depends_on.task_key),
        json!({ "depends_on_task_key": depends_on.task_key, "reason": reason }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    list_dependencies(db, current_user, task_key).await
}

/// 防环:从目标依赖出发沿 depends_on 方向遍历,若能回到当前任务说明成环。
/// 项目内全量依赖边一次拉取后在内存做 BFS,规模可控。
async fn creates_cycle(db: &DatabaseConnection, task_id: Uuid, depends_on_id: Uuid) -> Result<bool, TaskError> {
    #[derive(Debug, FromQueryResult)]
    struct DependencyEdge {
        task_id: Uuid,
        depends_on_task_id: Uuid,
    }
    // 防环 BFS 只认活跃任务两端的边:软删(回收站待恢复)任务的依赖边物理保留,
    // 若不过滤 deleted_at,会形成「途经已删任务」的假路径,误拒本合法的依赖
    // (对齐 blocked_by / blocks_open_count 计数查询的口径)。
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT td.task_id, td.depends_on_task_id FROM task_dependencies td JOIN tasks t ON t.id = td.task_id AND t.deleted_at IS NULL JOIN tasks d ON d.id = td.depends_on_task_id AND d.deleted_at IS NULL WHERE t.project_id = (SELECT project_id FROM tasks WHERE id = $1)",
        [task_id.into()],
    );
    let edges = DependencyEdge::find_by_statement(statement).all(db).await?;
    let mut graph: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for edge in edges {
        graph.entry(edge.task_id).or_default().push(edge.depends_on_task_id);
    }
    let mut queue: VecDeque<Uuid> = VecDeque::from([depends_on_id]);
    let mut visited: HashSet<Uuid> = HashSet::from([depends_on_id]);
    while let Some(current) = queue.pop_front() {
        if current == task_id {
            return Ok(true);
        }
        if let Some(next_ids) = graph.get(&current) {
            for next in next_ids {
                if visited.insert(*next) {
                    queue.push_back(*next);
                }
            }
        }
    }
    Ok(false)
}

// ---------- 周期顺延 ----------

/// 任务顺延到下一周期:旧周期关联打顺延标记并保留,新增下一周期关联(跨周期足迹);
/// 子任务无条件跟随顺延(含已完成)。只能在主任务上操作。
pub async fn defer_task(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<TaskView, TaskError> {
    let task = find_task(db, task_key, false).await?;
    require_write_role(db, current_user, task.project_id, "defer", Some(task.id)).await?;
    ensure_project_open_by_id(db, task.project_id).await?;
    if task.parent_task_id.is_some() {
        return Err(TaskError::InvalidInput("子任务周期跟随主任务，请在主任务上顺延".to_owned()));
    }
    // 源周期:未顺延且周期未关闭的关联里,active 优先,其次开始/创建时间最新。
    #[derive(Debug, FromQueryResult)]
    struct SourcePeriod {
        id: Uuid,
        name: String,
    }
    let source = SourcePeriod::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT p.id AS id, p.name AS name FROM task_periods tp JOIN periods p ON p.id = tp.period_id WHERE tp.task_id = $1 AND tp.deferred_at IS NULL AND p.status <> 'closed' AND p.deleted_at IS NULL ORDER BY (p.status = 'active') DESC, p.start_date DESC NULLS LAST, p.created_at DESC LIMIT 1",
        [task.id.into()],
    ))
    .one(db)
    .await?
    .ok_or_else(|| TaskError::InvalidInput("任务没有可顺延的周期关联".to_owned()))?;
    let target = match period_service::earliest_planned_period(db, task.project_id, Some(source.id)).await {
        Ok(Some(period)) => period,
        Ok(None) => return Err(TaskError::InvalidInput("请先创建下一个周期".to_owned())),
        Err(period_service::PeriodError::Database(error)) => {
            return Err(TaskError::Database(error));
        }
        Err(other) => return Err(TaskError::InvalidInput(other.to_string())),
    };
    let subtask_ids: Vec<Uuid> = tasks::Entity::find()
        .filter(tasks::Column::ParentTaskId.eq(task.id))
        .filter(tasks::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|subtask| subtask.id)
        .collect();
    let now = Utc::now();
    let txn = db.begin().await?;
    defer_one(&txn, task.id, source.id, target.id, now).await?;
    for subtask_id in &subtask_ids {
        defer_one(&txn, *subtask_id, source.id, target.id, now).await?;
    }
    write_task_log(
        &txn,
        current_user,
        &task,
        "defer",
        format!("顺延任务 {} 到周期「{}」", task.task_key, target.name),
        json!({"from_period": source.name, "to_period": target.name, "subtask_count": subtask_ids.len()}),
        None,
        None,
    )
    .await?;
    // 顺延是「和我直接相关」的变更 ⇒ 通知负责人 / 创建人 / 评审人（2026-10-11 补；此前完全静默）。
    let actor_name = actor_display_name(db, current_user.user_id).await?;
    let project = projects::Entity::find_by_id(task.project_id).one(db).await?.ok_or(TaskError::NotFound)?;
    let summary = format!("{actor_name} 把 {}「{}」顺延到了周期「{}」", task.task_key, task.title, target.name);
    notification_service::notify(
        &txn,
        &notification_service::task_audience(&task),
        current_user,
        &actor_name,
        &task,
        &project.project_key,
        notification_service::KIND_DEFERRED,
        summary,
    )
    .await?;
    txn.commit().await?;
    let mut view = TaskView::from(task);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    Ok(view)
}

/// 单条顺延写入:旧周期关联打顺延标记(已标记的跳过),下一周期关联缺失才补插,重复顺延幂等。
pub(crate) async fn defer_one<C>(conn: &C, task_id: Uuid, from_period_id: Uuid, to_period_id: Uuid, now: DateTime<Utc>) -> Result<(), TaskError>
where
    C: ConnectionTrait + Send + Sync,
{
    task_periods::Entity::update_many()
        .col_expr(task_periods::Column::DeferredAt, Expr::value(now))
        .filter(task_periods::Column::TaskId.eq(task_id))
        .filter(task_periods::Column::PeriodId.eq(from_period_id))
        .filter(task_periods::Column::DeferredAt.is_null())
        .exec(conn)
        .await?;
    // 原生 SQL 走 ON CONFLICT DO NOTHING,已存在(跨周期/此前顺延)时静默跳过。
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO task_periods (task_id, period_id, created_at, deferred_at) VALUES ($1, $2, $3, NULL) ON CONFLICT DO NOTHING",
        [task_id.into(), to_period_id.into(), now.into()],
    );
    conn.execute_raw(statement).await?;
    Ok(())
}

// ---------- 任务复制 ----------

/// 复制任务:字段 + 标签 + 里程碑关联随行,评论/附件/依赖/子任务不复制;
/// 副本总是根任务,落到项目默认状态列末尾,操作者成为创建人。
pub async fn copy_task(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<TaskView, TaskError> {
    let source = find_task(db, task_key, false).await?;
    let role = require_write_role(db, current_user, source.project_id, "copy", Some(source.id)).await?;
    let project = projects::Entity::find_by_id(source.project_id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TaskError::NotFound)?;
    ensure_project_open(&project)?;
    let txn = db.begin().await?;
    let status = find_status_for_create(&txn, project.id, None).await?;
    if status.category == "done" && !role.can_manage_project() {
        return Err(TaskError::ForbiddenAction(
            "项目默认状态为已完成时,仅项目管理员可以复制。".to_owned(),
        ));
    }
    let task_number = next_task_number(&txn, project.id).await?;
    let position = next_position_in_column(&txn, project.id, status.id).await?;
    let now = Utc::now();
    // 副本落完成列且是 bug 时继承源关闭结论；源本身没有结论说明它不是从完成列复制的，
    // 这时不能替它编一个 —— 拒绝，让人先决定这个缺陷算什么。
    let copy_resolution = if status.category == "done" && source.task_type == "bug" {
        match source.resolution.clone() {
            Some(value) => Some(value),
            None => {
                return Err(TaskError::InvalidInput(
                    "复制到完成列的缺陷必须有关闭结论: 源任务没有结论时, 先复制到未完成状态, 关闭时再给结论".to_owned(),
                ));
            }
        }
    } else {
        None
    };
    let copy = tasks::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_key: Set(format!("{}-{}", project.project_key, task_number)),
        project_id: Set(project.id),
        parent_task_id: Set(None),
        client_request_id: Set(None),
        status_id: Set(status.id),
        position: Set(position),
        milestone_id: Set(source.milestone_id),
        title: Set(source.title.clone()),
        description: Set(source.description.clone()),
        priority: Set(source.priority.clone()),
        task_type: Set(source.task_type.clone()),
        resolution: Set(copy_resolution),
        reporter_id: Set(current_user.user_id),
        assignee_id: Set(source.assignee_id),
        reviewer_id: Set(source.reviewer_id),
        start_at: Set(source.start_at),
        due_at: Set(source.due_at),
        estimated_hours: Set(source.estimated_hours),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
        task_number: Set(task_number),
    }
    .insert(&txn)
    .await?;
    let label_rows = task_labels::Entity::find().filter(task_labels::Column::TaskId.eq(source.id)).all(&txn).await?;
    for row in label_rows {
        task_labels::ActiveModel {
            task_id: Set(copy.id),
            label_id: Set(row.label_id),
            created_at: Set(now),
        }
        .insert(&txn)
        .await?;
    }
    // 副本是根任务,沿用源任务的非关闭周期关联。源任务在待办池(没有周期)时副本也留在待办池,
    // 不再因为项目开了周期就拒复制 —— 空集合现在是合法状态(2026-11-24 产品口径)。
    let source_period_ids: Vec<Uuid> = task_periods::Entity::find()
        .filter(task_periods::Column::TaskId.eq(source.id))
        .all(&txn)
        .await?
        .into_iter()
        .map(|link| link.period_id)
        .collect();
    let copy_period_ids: Vec<Uuid> = if source_period_ids.is_empty() {
        Vec::new()
    } else {
        periods::Entity::find()
            .filter(periods::Column::ProjectId.eq(project.id))
            .filter(periods::Column::DeletedAt.is_null())
            .filter(periods::Column::Status.ne("closed"))
            .filter(periods::Column::Id.is_in(source_period_ids))
            .all(&txn)
            .await?
            .into_iter()
            .map(|period| period.id)
            .collect()
    };
    if !copy_period_ids.is_empty() {
        let rows: Vec<task_periods::ActiveModel> = copy_period_ids
            .iter()
            .map(|period_id| task_periods::ActiveModel {
                task_id: Set(copy.id),
                period_id: Set(*period_id),
                created_at: Set(now),
                deferred_at: Set(None),
            })
            .collect();
        task_periods::Entity::insert_many(rows).exec(&txn).await?;
    }
    // 副本沿用了原负责人,与其新建任务同等待遇,分配即通知。
    if let Some(assignee_id) = copy.assignee_id {
        let actor_name = actor_display_name(db, current_user.user_id).await?;
        notify_task_event(&txn, &[assignee_id], current_user, &actor_name, &copy, &project.project_key, notification_service::KIND_ASSIGNED).await?;
    }
    write_task_log(
        &txn,
        current_user,
        &copy,
        "copy",
        format!("复制任务 {} 为 {}", source.task_key, copy.task_key),
        json!({ "source_task_key": source.task_key }),
        None,
        serde_json::to_value(&copy).ok(),
    )
    .await?;
    txn.commit().await?;
    let mut view = TaskView::from(copy);
    hydrate_views(db, std::slice::from_mut(&mut view)).await?;
    Ok(view)
}

// ---------- 回收站 ----------

#[derive(Debug, Serialize)]
pub struct DeletedTaskItem {
    pub id: Uuid,
    pub task_key: String,
    pub title: String,
    pub status_name: String,
    /// 全局回收站(跨项目)需要标明任务归属;项目内回收站也带,前端省一次项目名映射。
    pub project_key: String,
    pub project_name: String,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by_name: Option<String>,
    pub delete_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListDeletedTasksQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

impl ListDeletedTasksQuery {
    fn normalized(&self) -> (u64, u64) {
        (self.page.unwrap_or(1).max(1), self.page_size.unwrap_or(30).clamp(1, 100))
    }
}

#[derive(Debug, Serialize)]
pub struct DeletedTaskListResponse {
    pub items: Vec<DeletedTaskItem>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}

/// 已逻辑删除的任务清单,供回收站展示与恢复(恢复走既有 restore 用例)。
///
/// ⚠️ 2026-10-04：原来是写死的 `.limit(200)` + 响应只有 `items`。回收站是恢复已删任务的
/// **唯一入口**，超过 200 条时被截断的那批在界面上看不见、也就恢复不了
/// （界面虽写了「最多展示最近 200 条」，但没有任何「往后翻」的出路）。改成与其它 list 一致的真分页。
pub async fn list_deleted_tasks(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, query: &ListDeletedTasksQuery) -> Result<DeletedTaskListResponse, TaskError> {
    let project = find_project(db, project_key).await?;
    require_read_role(db, current_user, project.id).await?;
    let (page, page_size) = query.normalized();
    let statement = tasks::Entity::find().filter(tasks::Column::ProjectId.eq(project.id)).filter(tasks::Column::DeletedAt.is_not_null());
    // ⚠️ 总数必须在 `.offset()`/`.limit()` **之前**算 —— 之后算出来的只是本页条数。
    let total = statement.clone().count(db).await?;
    let mut rows = statement.order_by_desc(tasks::Column::DeletedAt).offset((page - 1) * page_size).limit(page_size + 1).all(db).await?;
    let has_more = rows.len() > page_size as usize;
    rows.truncate(page_size as usize);
    let items = hydrate_deleted_task_items(db, rows).await?;
    Ok(DeletedTaskListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 全局回收站(独立 /recycle-bin 页「任务」tab):列出当前用户**可见项目**里已逻辑删除的任务,
/// 与项目内回收站同一套分页口径;超管全量。
///
/// 所属项目已删除的任务不在此列 —— 项目软删不级联任务,那些任务随项目整体恢复,
/// 入口在「项目」tab(先恢复项目,任务自然回来)。
pub async fn list_all_deleted_tasks(db: &DatabaseConnection, current_user: &CurrentUser, query: &ListDeletedTasksQuery) -> Result<DeletedTaskListResponse, TaskError> {
    let (page, page_size) = query.normalized();
    // 存活项目的 EXISTS 关联子查询(与 wiki::list 的 live_project_exists 同款):
    // 项目只做逻辑删除且不级联软删任务,全局列表必须自己排除「所属项目已删除」的残留任务。
    let sub = sea_orm::sea_query::Query::select()
        .expr(Expr::val(1))
        .from(projects::Entity)
        .and_where(sea_orm::sea_query::ExprTrait::eq(
            Expr::col((projects::Entity, projects::Column::Id)),
            Expr::col((tasks::Entity, tasks::Column::ProjectId)),
        ))
        .and_where(projects::Column::DeletedAt.is_null())
        .to_owned();
    let mut statement = tasks::Entity::find().filter(tasks::Column::DeletedAt.is_not_null()).filter(Expr::exists(sub));
    if !current_user.system_role.is_super_admin() {
        let ids = authz::visible_project_ids(db, current_user.user_id).await?;
        if ids.is_empty() {
            return Ok(DeletedTaskListResponse {
                items: vec![],
                page,
                page_size,
                has_more: false,
                total: 0,
            });
        }
        statement = statement.filter(tasks::Column::ProjectId.is_in(ids));
    }
    // ⚠️ 总数必须在 `.offset()`/`.limit()` **之前**算。
    let total = statement.clone().count(db).await?;
    let mut rows = statement.order_by_desc(tasks::Column::DeletedAt).offset((page - 1) * page_size).limit(page_size + 1).all(db).await?;
    let has_more = rows.len() > page_size as usize;
    rows.truncate(page_size as usize);
    let items = hydrate_deleted_task_items(db, rows).await?;
    Ok(DeletedTaskListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 已删任务的批量回填:状态名 / 删除人 / 所属项目 key+name,项目内与全局两个回收站共用。
async fn hydrate_deleted_task_items(db: &DatabaseConnection, rows: Vec<tasks::Model>) -> Result<Vec<DeletedTaskItem>, TaskError> {
    let user_ids: HashSet<Uuid> = rows.iter().filter_map(|row| row.deleted_by).collect();
    let status_ids: HashSet<Uuid> = rows.iter().map(|row| row.status_id).collect();
    let project_ids: HashSet<Uuid> = rows.iter().map(|row| row.project_id).collect();
    let user_names: HashMap<Uuid, String> = if user_ids.is_empty() {
        HashMap::new()
    } else {
        users::Entity::find()
            .filter(users::Column::Id.is_in(user_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|user| (user.id, user.display_name))
            .collect()
    };
    let status_names: HashMap<Uuid, String> = if status_ids.is_empty() {
        HashMap::new()
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|status| (status.id, status.name))
            .collect()
    };
    let project_map: HashMap<Uuid, (String, String)> = if project_ids.is_empty() {
        HashMap::new()
    } else {
        projects::Entity::find()
            .filter(projects::Column::Id.is_in(project_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|project| (project.id, (project.project_key, project.name)))
            .collect()
    };
    let items = rows
        .into_iter()
        .map(|row| {
            let (project_key, project_name) = project_map.get(&row.project_id).cloned().unwrap_or_default();
            DeletedTaskItem {
                status_name: status_names.get(&row.status_id).cloned().unwrap_or_default(),
                deleted_by_name: row.deleted_by.and_then(|id| user_names.get(&id).cloned()),
                id: row.id,
                task_key: row.task_key,
                title: row.title,
                project_key,
                project_name,
                deleted_at: row.deleted_at,
                delete_reason: row.delete_reason,
            }
        })
        .collect();
    Ok(items)
}

// ---------- 项目级依赖边(甘特图用) ----------

#[derive(Debug, Serialize)]
pub struct ProjectDependencyEdge {
    pub dependency_id: Uuid,
    /// 被阻塞任务。标题与完成状态也带上:hover 清单直接取自边表,前端不必再建任务索引(跨项目列表/工作台没法低成本建索引)。
    pub task_key: String,
    pub task_title: String,
    pub task_is_done: bool,
    /// 阻塞方任务。
    pub depends_on_task_key: String,
    pub depends_on_title: String,
    pub is_done: bool,
}

#[derive(Debug, Serialize)]
pub struct ProjectDependencyListResponse {
    pub items: Vec<ProjectDependencyEdge>,
}

/// 项目内全部依赖边一次拉取,甘特图连线与列表都复用。
pub async fn list_project_dependencies(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<ProjectDependencyListResponse, TaskError> {
    let project = find_project(db, project_key).await?;
    require_read_role(db, current_user, project.id).await?;
    #[derive(Debug, FromQueryResult)]
    struct DependencyRow {
        id: Uuid,
        task_id: Uuid,
        depends_on_task_id: Uuid,
    }
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT td.id, td.task_id, td.depends_on_task_id FROM task_dependencies td JOIN tasks t ON t.id = td.task_id WHERE t.project_id = $1",
        [project.id.into()],
    );
    let rows = DependencyRow::find_by_statement(statement).all(db).await?;
    let mut task_ids: Vec<Uuid> = rows.iter().map(|row| row.task_id).collect();
    task_ids.extend(rows.iter().map(|row| row.depends_on_task_id));
    let related: HashMap<Uuid, tasks::Model> = if task_ids.is_empty() {
        HashMap::new()
    } else {
        tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(task_ids))
            .filter(tasks::Column::DeletedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|model| (model.id, model))
            .collect()
    };
    let status_ids: HashSet<Uuid> = related.values().map(|model| model.status_id).collect();
    let done_status: HashSet<Uuid> = if status_ids.is_empty() {
        HashSet::new()
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids))
            .filter(project_statuses::Column::Category.eq("done"))
            .all(db)
            .await?
            .into_iter()
            .map(|status| status.id)
            .collect()
    };
    let items = rows
        .into_iter()
        .filter_map(|row| {
            let blocked = related.get(&row.task_id)?;
            let blocker = related.get(&row.depends_on_task_id)?;
            Some(ProjectDependencyEdge {
                dependency_id: row.id,
                task_key: blocked.task_key.clone(),
                task_title: blocked.title.clone(),
                task_is_done: done_status.contains(&blocked.status_id),
                depends_on_task_key: blocker.task_key.clone(),
                depends_on_title: blocker.title.clone(),
                is_done: done_status.contains(&blocker.status_id),
            })
        })
        .collect();
    Ok(ProjectDependencyListResponse { items })
}

// ---------- 任务导出 ----------

fn csv_escape(value: String) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

/// 按当前筛选全量导出项目任务为 CSV,列含状态/负责人/里程碑/标签等展示名。
pub async fn export_project_tasks_csv(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, query: &ListTasksQuery) -> Result<String, TaskError> {
    let project = find_project(db, project_key).await?;
    require_read_role(db, current_user, project.id).await?;
    let statement = build_task_statement(db, &project, query).await?;
    let mut views: Vec<TaskView> = statement
        .order_by_desc(tasks::Column::CreatedAt)
        .order_by_desc(tasks::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(TaskView::from)
        .collect();
    hydrate_views(db, &mut views).await?;

    // 里程碑/状态/创建者/父任务 key 映射——就地补查,不污染 TaskView 结构体。
    let milestone_ids: HashSet<Uuid> = views.iter().filter_map(|v| v.milestone_id).collect();
    let milestone_names: HashMap<Uuid, String> = if milestone_ids.is_empty() {
        HashMap::new()
    } else {
        milestones::Entity::find()
            .filter(milestones::Column::Id.is_in(milestone_ids))
            .all(db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|m| (m.id, m.name))
            .collect()
    };
    let status_ids: HashSet<Uuid> = views.iter().map(|v| v.status_id).collect();
    let status_names: HashMap<Uuid, String> = if status_ids.is_empty() {
        HashMap::new()
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids))
            .all(db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|s| (s.id, s.name))
            .collect()
    };
    let reporter_ids: HashSet<Uuid> = views.iter().map(|v| v.reporter_id).collect();
    let reporter_names: HashMap<Uuid, String> = if reporter_ids.is_empty() {
        HashMap::new()
    } else {
        users::Entity::find()
            .filter(users::Column::Id.is_in(reporter_ids))
            .all(db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|u| (u.id, u.display_name))
            .collect()
    };
    let parent_ids: HashSet<Uuid> = views.iter().filter_map(|v| v.parent_task_id).collect();
    let parent_keys: HashMap<Uuid, String> = if parent_ids.is_empty() {
        HashMap::new()
    } else {
        tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(parent_ids))
            .all(db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|t| (t.id, t.task_key))
            .collect()
    };

    let exported_rows = views.len();
    // 表头用**导入也认的那套词汇**（小写 + 下划线），这样导出的文件能直接当导入的模板用；
    // 后面几列（reporter / 时间戳 / description / parent_key）导入不支持，纯信息列。
    let mut csv = String::from("task_key,title,status,priority,assignee,reviewer,reporter,task_type,milestone,labels,start_at,due_at,estimated_hours,created_at,updated_at,description,parent_key\n");
    for view in views {
        // ⚠️ 分隔符必须与导入一致（导入按 `|` 切，也兼容 `;`）：此前导出用 `;`、导入用 `|`，
        // 导回去会把「a;b」整个当成一个标签名，凭空建出一个不存在的标签。
        let labels = view.labels.iter().map(|label| label.name.clone()).collect::<Vec<_>>().join("|");
        csv.push_str(
            &[
                view.task_key,
                view.title,
                status_names.get(&view.status_id).cloned().unwrap_or_default(),
                view.priority,
                view.assignee_name.clone().unwrap_or_default(),
                view.reviewer_name.clone().unwrap_or_default(),
                reporter_names.get(&view.reporter_id).cloned().unwrap_or_default(),
                view.task_type,
                view.milestone_id.and_then(|id| milestone_names.get(&id).cloned()).unwrap_or_default(),
                labels,
                view.start_at.map(|value| value.to_rfc3339()).unwrap_or_default(),
                view.due_at.map(|value| value.to_rfc3339()).unwrap_or_default(),
                view.estimated_hours.map(|h| h.to_string()).unwrap_or_default(),
                view.created_at.to_rfc3339(),
                view.updated_at.to_rfc3339(),
                view.description.clone().unwrap_or_default(),
                view.parent_task_id.and_then(|id| parent_keys.get(&id).cloned()).unwrap_or_default(),
            ]
            .into_iter()
            .map(csv_escape)
            .collect::<Vec<_>>()
            .join(","),
        );
        csv.push('\n');
    }
    // 导出是数据外泄路径，必须留痕（docs/13 L-6.3；对比 audit 模块导出早有审计）
    write_task_export_log(db, current_user, project.id, &project.project_key, exported_rows).await?;
    Ok(csv)
}

/// 任务导出审计日志（module='task', action='export'）。
async fn write_task_export_log(db: &DatabaseConnection, actor: &CurrentUser, project_id: Uuid, project_key: &str, exported_rows: usize) -> Result<(), TaskError> {
    crate::modules::audit::writer::insert(
        db,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "task",
            action: "export".to_owned(),
            project_id: Some(project_id),
            task_id: None,
            target_type: "export".to_owned(),
            target_id: Some(project_id),
            summary: format!("导出项目 {project_key} 任务 CSV（{exported_rows} 行）"),
            diff: Some(json!({ "exported_rows": exported_rows, "format": "csv" })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    Ok(())
}

// ——— CSV Import with dry-run ————

#[derive(Debug, Deserialize)]
pub struct ImportTasksRequest {
    pub csv_text: String,
}

#[derive(Debug, Serialize)]
pub struct ImportRowResult {
    pub line: usize,
    pub task_key: String,
    pub action: String, // "create" | "skip"
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ImportResult {
    pub dry_run: bool,
    pub total: usize,
    pub created: usize,
    pub skipped: usize,
    pub rows: Vec<ImportRowResult>,
}

/// 简单 CSV 解析器，支持双引号包裹和引号内转义
fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else {
            match c {
                '"' => in_quotes = true,
                ',' => {
                    cur.push(std::mem::take(&mut cell));
                }
                '\n' | '\r' => {
                    if c == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    cur.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut cur));
                }
                other => cell.push(other),
            }
        }
    }
    // 最后一行
    if !cell.is_empty() || !cur.is_empty() {
        cur.push(cell);
        rows.push(cur);
    }

    if rows.is_empty() {
        return Err("CSV 为空".to_owned());
    }
    Ok(rows)
}

/// CSV 导入认的列（写进报错文案，用户照着改表头）。
const IMPORT_COLUMNS: &str = "task_key,title,status,priority,assignee,reviewer,task_type,milestone,labels,start_at,due_at,description";

/// 从 CSV **批量新建**任务 —— 定位是「把别的系统里的任务一次性搬进来」。
///
/// ⚠️ **只新建，不更新**：`task_key` 在库里已存在 ⇒ 该行报错跳过，**绝不覆盖**。
///
/// 为什么不做更新：改任务状态在正常路径上要过一串闸门 —— 流转规则、交接单门槛、
/// 乐观锁（docs/21 第 4 层）、周期自动关闭 / 里程碑自动达成、通知与审计留痕。
/// 而「按 key 找到任务然后直接 `status_id = Set(...)`」把这些**全部绕过**，
/// 等于给状态机开了个后门。要改已有任务，请走任务详情页或看板。
///
/// 与其它写路径一致的两条门禁：**Member+**（不是 Viewer）+ **项目未归档**。
pub async fn import_project_tasks_csv(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, req: ImportTasksRequest, dry_run: bool) -> Result<ImportResult, TaskError> {
    let project = find_project(db, project_key).await?;
    // 导入是**写**操作（建任务 / 建状态列 / 建标签）⇒ Member+，不是 Viewer。
    require_write_role(db, current_user, project.id, "import", None).await?;
    // 归档 / 关闭的项目不接受导入（与 transition / delete 等写路径同一条门禁）。
    ensure_project_open_by_id(db, project.id).await?;

    let rows = parse_csv(&req.csv_text).map_err(TaskError::InvalidInput)?;
    if rows.len() < 2 {
        return Err(TaskError::InvalidInput("CSV 至少需要表头 + 一行数据".to_owned()));
    }
    let header = &rows[0];
    let data_rows = &rows[1..];

    // 列名匹配：本仓表头 + 常见「别的系统导出的」表头（Jira 的 Key / Summary / Issue Type…），
    // 大小写不敏感。
    // ⚠️ 认不出 title 就**直接报错** —— 否则表现为「每一行都被跳过」，用户完全看不出原因
    //    （这正是「导出的文件粘回来一行都进不去」那个坑的成因）。
    let col_idx = |aliases: &[&str]| -> Option<usize> {
        header.iter().position(|h| {
            let h = h.trim();
            aliases.iter().any(|a| h.eq_ignore_ascii_case(a))
        })
    };
    let idx_task_key = col_idx(&["task_key", "Key", "Issue key", "Issue Key", "ID"]);
    let idx_title = col_idx(&["title", "Summary", "Name"]);
    let idx_status = col_idx(&["status", "Status"]);
    let idx_assignee = col_idx(&["assignee", "Assignee"]);
    let idx_reviewer = col_idx(&["reviewer", "Reviewer"]);
    let idx_priority = col_idx(&["priority", "Priority"]);
    let idx_task_type = col_idx(&["task_type", "Task Type", "Issue Type"]);
    let idx_milestone = col_idx(&["milestone", "Milestone"]);
    let idx_labels = col_idx(&["labels", "Labels"]);
    let idx_start_at = col_idx(&["start_at", "Start Date"]);
    let idx_due_at = col_idx(&["due_at", "Due Date"]);
    let idx_description = col_idx(&["description", "Description"]);
    if idx_title.is_none() {
        return Err(TaskError::InvalidInput(format!(
            "CSV 缺少标题列：表头里必须有 `title`（也认 `Summary` / `Name`）。可识别的列：{IMPORT_COLUMNS}"
        )));
    }

    // 状态列 / 标签 / 里程碑按名字预索引（不存在时按需创建）
    let statuses = project_statuses::Entity::find().filter(project_statuses::Column::ProjectId.eq(project.id)).all(db).await?;
    let mut status_by_name: HashMap<String, Uuid> = HashMap::new();
    for s in &statuses {
        status_by_name.entry(s.name.clone()).or_insert(s.id);
    }

    let labels_all = labels::Entity::find().filter(labels::Column::ProjectId.eq(project.id)).all(db).await?;
    let mut label_by_name: HashMap<String, Uuid> = HashMap::new();
    for l in &labels_all {
        label_by_name.entry(l.name.clone()).or_insert(l.id);
    }

    let milestones_all = milestones::Entity::find()
        .filter(milestones::Column::ProjectId.eq(project.id))
        .filter(milestones::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let mut milestone_by_name: HashMap<String, Uuid> = HashMap::new();
    for m in &milestones_all {
        milestone_by_name.entry(m.name.clone()).or_insert(m.id);
    }

    // ⚠️ `tasks.task_key` 是**全表唯一**（不是项目内唯一），而且**软删的任务照样占着 key**
    // ⇒ 冲突检测必须查全库；否则 INSERT 会撞唯一索引、整批 500。
    let all_keys: Vec<(String, Uuid, Option<DateTime<Utc>>)> = tasks::Entity::find()
        .select_only()
        .column(tasks::Column::TaskKey)
        .column(tasks::Column::ProjectId)
        .column(tasks::Column::DeletedAt)
        .into_tuple()
        .all(db)
        .await?;
    let mut key_owner: HashMap<String, (Uuid, bool)> = HashMap::new();
    for (key, owner_project_id, deleted_at) in all_keys {
        key_owner.insert(key, (owner_project_id, deleted_at.is_some()));
    }

    // 人按「显示名 / 账号」匹配（迁移数据里通常只有名字）
    let all_users = users::Entity::find().all(db).await?;
    let mut user_by_name: HashMap<String, Uuid> = HashMap::new();
    for u in &all_users {
        user_by_name.entry(u.display_name.clone()).or_insert(u.id);
        user_by_name.entry(u.account.clone()).or_insert(u.id);
    }

    let mut results: Vec<ImportRowResult> = Vec::new();
    let mut created = 0usize;
    let mut skipped = 0usize;
    // 同一份 CSV 里两行用同一个 key 也要拦住（否则第二行撞唯一索引）
    let mut seen_keys: HashSet<String> = HashSet::new();
    // 项目一个状态列都没有时兜底建一个，建过就复用（不要每行都建）
    let mut fallback_status_id: Option<Uuid> = None;

    for (i, cells) in data_rows.iter().enumerate() {
        let line = i + 2; // 表头是第 1 行
        let cell = |idx: Option<usize>| -> Option<String> { idx.and_then(|i| cells.get(i)).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) };

        let task_key = cell(idx_task_key).map(|s| TaskKey::normalize(&s)).filter(|s| !s.is_empty());
        let key_label = task_key.clone().unwrap_or_else(|| "(自动生成)".to_owned());

        // ① 标题必填
        let Some(title) = cell(idx_title) else {
            results.push(ImportRowResult {
                line,
                task_key: task_key.clone().unwrap_or_else(|| "?".to_owned()),
                action: "skip".into(),
                ok: false,
                error: Some("title 为空".to_owned()),
            });
            skipped += 1;
            continue;
        };

        // ② ⚠️ 只新建：key 已存在 ⇒ 该行报错跳过，绝不覆盖
        if let Some(key) = &task_key
            && let Some((owner_project_id, was_deleted)) = key_owner.get(key)
        {
            let owner = if *owner_project_id == project.id { "本项目" } else { "另一个项目" };
            let deleted_note = if *was_deleted { "，且该任务已被删除（key 仍被占用）" } else { "" };
            results.push(ImportRowResult {
                line,
                task_key: key.clone(),
                action: "skip".into(),
                ok: false,
                error: Some(format!("{key} 已存在于{owner}{deleted_note}；导入只用于首次新建，不覆盖已有任务。要改它请用任务详情页或看板")),
            });
            skipped += 1;
            continue;
        }
        if let Some(key) = &task_key
            && !seen_keys.insert(key.clone())
        {
            results.push(ImportRowResult {
                line,
                task_key: key.clone(),
                action: "skip".into(),
                ok: false,
                error: Some(format!("{key} 在本文件里重复出现")),
            });
            skipped += 1;
            continue;
        }

        // ③ 解析各列
        let status_name = cell(idx_status);
        let status_id = status_name.as_ref().and_then(|n| status_by_name.get(n).copied());
        let need_create_status = status_name.as_ref().is_some_and(|n| !status_by_name.contains_key(n));

        let priority = cell(idx_priority).unwrap_or_else(|| "none".to_owned());
        let task_type = cell(idx_task_type);
        let description = cell(idx_description);

        let milestone_id = cell(idx_milestone).and_then(|n| milestone_by_name.get(&n).copied());
        let assignee_raw = cell(idx_assignee);
        let assignee_id = assignee_raw.as_ref().and_then(|n| user_by_name.get(n).copied());
        let reviewer_raw = cell(idx_reviewer);
        let reviewer_id = reviewer_raw.as_ref().and_then(|n| user_by_name.get(n).copied());

        // labels：本仓约定用 `|`，历史上导出用过 `;` ⇒ 两种都认
        let label_names: Vec<String> = cell(idx_labels)
            .map(|s| s.split(['|', ';']).map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect())
            .unwrap_or_default();
        let need_create_labels: Vec<String> = label_names.iter().filter(|n| !label_by_name.contains_key(n.as_str())).cloned().collect();

        let start_at = cell(idx_start_at).and_then(|s| parse_iso8601(&s));
        let due_at = cell(idx_due_at).and_then(|s| parse_iso8601(&s));

        // ④ dry-run：只报「会做什么」，一个字节都不写
        if dry_run {
            let mut warnings: Vec<String> = Vec::new();
            if need_create_status {
                warnings.push(format!(
                    "状态列「{}」不存在，会新建（类别为 todo，需要的话导入后到项目设置里改成正确类别）",
                    status_name.as_deref().unwrap_or_default()
                ));
            }
            if !need_create_labels.is_empty() {
                warnings.push(format!("标签 {} 不存在，会自动创建", need_create_labels.join(", ")));
            }
            if assignee_raw.is_some() && assignee_id.is_none() {
                warnings.push("assignee 没匹配到用户，会留空".to_owned());
            }
            if reviewer_raw.is_some() && reviewer_id.is_none() {
                warnings.push("reviewer 没匹配到用户，会留空".to_owned());
            }
            results.push(ImportRowResult {
                line,
                task_key: key_label,
                action: "create".into(),
                ok: true,
                error: if warnings.is_empty() { None } else { Some(warnings.join("；")) },
            });
            continue;
        }

        // ⑤ 正式导入 —— 每行一个事务，一行失败不影响其它行
        let txn = db.begin().await?;
        let now = Utc::now();

        // 状态列不存在就建（类别 todo）
        let mut final_status_id = status_id;
        if let Some(name) = status_name.as_ref().filter(|n| !status_by_name.contains_key(*n)) {
            let new_id = Uuid::now_v7();
            project_statuses::ActiveModel {
                id: Set(new_id),
                project_id: Set(project.id),
                name: Set(name.clone()),
                category: Set("todo".to_owned()),
                sort_order: Set(statuses.len() as i32),
                is_default: Set(false),
                created_at: Set(now),
                updated_at: Set(now),
            }
            .insert(&txn)
            .await?;
            final_status_id = Some(new_id);
            status_by_name.insert(name.clone(), new_id);
        }
        let status_id_for_task = match final_status_id {
            Some(id) => id,
            None => match fallback_status_id {
                Some(id) => id,
                None => {
                    // 项目一个状态列都没有（正常建项目会播 4 列）——兜底建一个，建过就复用
                    let new_id = Uuid::now_v7();
                    project_statuses::ActiveModel {
                        id: Set(new_id),
                        project_id: Set(project.id),
                        name: Set("待办".to_owned()),
                        category: Set("todo".to_owned()),
                        sort_order: Set(0),
                        is_default: Set(true),
                        created_at: Set(now),
                        updated_at: Set(now),
                    }
                    .insert(&txn)
                    .await?;
                    fallback_status_id = Some(new_id);
                    status_by_name.insert("待办".to_owned(), new_id);
                    new_id
                }
            },
        };

        // 标签不存在就建
        let mut final_label_ids: Vec<Uuid> = Vec::new();
        for ln in &label_names {
            if let Some(lid) = label_by_name.get(ln) {
                final_label_ids.push(*lid);
            } else {
                let new_label = labels::ActiveModel {
                    id: Set(Uuid::now_v7()),
                    project_id: Set(project.id),
                    name: Set(ln.clone()),
                    created_at: Set(now),
                }
                .insert(&txn)
                .await?;
                label_by_name.insert(ln.clone(), new_label.id);
                final_label_ids.push(new_label.id);
            }
        }

        let new_task = create_task_in_txn(
            &txn,
            &project,
            current_user,
            now,
            task_key.as_deref(),
            &title,
            &priority,
            status_id_for_task,
            assignee_id,
            reviewer_id,
            task_type.as_deref(),
            milestone_id,
            start_at,
            due_at,
            description,
        )
        .await?;
        for lid in &final_label_ids {
            task_labels::ActiveModel {
                task_id: Set(new_task.id),
                label_id: Set(*lid),
                created_at: Set(now),
            }
            .insert(&txn)
            .await?;
        }
        txn.commit().await?;

        // 记下这个 key 已被占用（同一次导入里后面的行不许再用）
        key_owner.insert(new_task.task_key.clone(), (project.id, false));
        results.push(ImportRowResult {
            line,
            task_key: new_task.task_key,
            action: "create".into(),
            ok: true,
            error: None,
        });
        created += 1;
    }

    Ok(ImportResult {
        dry_run,
        total: data_rows.len(),
        created,
        skipped,
        rows: results,
    })
}

/// CSV 导入专用的建任务路径（只在事务内用）。
///
/// ⚠️ 与 `create_project_task` 的差别都是**有意**的：
/// - **不发 `task.created` webhook、不发站内通知** —— 导入是「把历史数据搬进来」，
///   不是「刚发生了这件事」，通知一批历史任务的负责人是噪声；
/// - **不走流转规则** —— 它只负责按给定状态列落库，没有「从 A 到 B」的语义；
/// - 审计 action 用 `task_imported_created`，与手动新建区分开。
#[allow(clippy::too_many_arguments)]
async fn create_task_in_txn(
    txn: &sea_orm::DatabaseTransaction,
    project: &projects::Model,
    current_user: &CurrentUser,
    now: DateTime<Utc>,
    explicit_key: Option<&str>,
    title: &str,
    priority: &str,
    status_id: Uuid,
    assignee_id: Option<Uuid>,
    reviewer_id: Option<Uuid>,
    task_type: Option<&str>,
    milestone_id: Option<Uuid>,
    start_at: Option<DateTime<Utc>>,
    due_at: Option<DateTime<Utc>>,
    description: Option<String>,
) -> Result<tasks::Model, TaskError> {
    // 在事务内重新读最新 seed（循环前的 project 可能过时）
    let project_latest = projects::Entity::find_by_id(project.id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(txn)
        .await?
        .ok_or(TaskError::NotFound)?;
    let task_number = project_latest.task_number_seed + 1;
    let task_key = if let Some(k) = explicit_key {
        k.to_ascii_uppercase()
    } else {
        format!("{}-{}", project.project_key.to_ascii_uppercase(), task_number)
    };
    let task_type = task_type.unwrap_or("feature").to_owned();
    // ⚠️ 必须排在目标列末尾：写死 0 会让一批导入任务全挤在 position 0 上互相撞号，
    // 看板列内顺序直接退化。
    let position = next_position_in_column(txn, project.id, status_id).await?;

    let task = tasks::ActiveModel {
        id: Set(Uuid::now_v7()),
        task_key: Set(task_key),
        project_id: Set(project.id),
        parent_task_id: Set(None),
        client_request_id: Set(None),
        status_id: Set(status_id),
        position: Set(position),
        milestone_id: Set(milestone_id),
        title: Set(title.to_owned()),
        description: Set(description),
        priority: Set(priority.to_owned()),
        task_type: Set(task_type),
        // 导入是搬历史数据，历史关闭结论不可考，留空（可在完成列内经 update 补录）。
        resolution: Set(None),
        reporter_id: Set(current_user.user_id),
        assignee_id: Set(assignee_id),
        reviewer_id: Set(reviewer_id),
        start_at: Set(start_at),
        due_at: Set(due_at),
        estimated_hours: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
        task_number: Set(task_number),
    }
    .insert(txn)
    .await?;

    let mut pam: projects::ActiveModel = project_latest.clone().into();
    pam.task_number_seed = Set(project_latest.task_number_seed + 1);
    pam.updated_at = Set(now);
    pam.save(txn).await?;

    crate::modules::audit::writer::insert(
        txn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "task",
            action: "task_imported_created".to_owned(),
            project_id: Some(project.id),
            task_id: Some(task.id),
            target_type: "task".to_owned(),
            target_id: Some(task.id),
            summary: format!("CSV 导入创建任务 {}", task.task_key),
            diff: None,
            snapshot: None,
            output_snapshot: serde_json::to_value(&task).ok(),
            result: None,
        },
    )
    .await?;

    Ok(task)
}

fn parse_iso8601(s: &str) -> Option<DateTime<Utc>> {
    // 支持 2026-09-20T00:00:00Z 或 2026-09-20T00:00:00+08:00 或 2026-09-20 转为当天 00:00 UTC
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(nd) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(nd.and_hms_opt(0, 0, 0).unwrap().and_utc());
    }
    None
}

#[cfg(test)]
mod cross_project_order_tests {
    use super::*;

    /// 跨项目列表的键序 = 未完成 → 优先级 → 到期 → 父先子后 → task_number → id。
    /// 网页端 /tasks、工作台「我的任务」、客户端右栏「任务」共用这一份顺序,
    /// 项目没有 DB 级测试脚手架 ⇒ 拿 build 出来的 SQL 文本当判据。
    #[test]
    fn order_keys_are_unfinished_then_priority_then_due() {
        let mut query = tasks::Entity::find().into_query();
        apply_cross_project_order(&mut query);
        let (sql, _) = query.build(PostgresQueryBuilder);
        let order = sql.split("ORDER BY").nth(1).expect("语句里必须带 ORDER BY");
        let keys = [
            "CASE WHEN ps.category IN ('done', 'canceled') THEN 1 ELSE 0 END",
            "CASE r.priority WHEN 'urgent' THEN 0",
            "CASE WHEN r.due_at IS NULL THEN 1 ELSE 0 END",
            "SELECT r.due_at FROM tasks r",
            "(tasks.parent_task_id IS NOT NULL)",
            "\"task_number\"",
            "\"id\"",
        ];
        let mut at = 0usize;
        for key in keys {
            let found = order[at..].find(key).unwrap_or_else(|| panic!("ORDER BY 里缺 `{key}`,实际:{order}"));
            at += found + key.len();
        }
    }
}

#[cfg(test)]
mod reviewer_default_tests {
    use super::*;

    fn uuid() -> Uuid {
        Uuid::new_v4()
    }

    /// 指派给别人又没填评审人 ⇒ 创建者补位。这条对主任务、子任务、阶段链是同一条规则。
    #[test]
    fn creator_reviews_what_they_hand_out() {
        let me = uuid();
        let other = uuid();
        assert_eq!(default_reviewer_id(me, Some(other), None), Some(me));
    }

    /// 填了就听填的，不拿创建者去覆盖别人的指定。
    #[test]
    fn explicit_reviewer_wins() {
        let me = uuid();
        let other = uuid();
        let picked = uuid();
        assert_eq!(default_reviewer_id(me, Some(other), Some(picked)), Some(picked));
    }

    /// 负责人是自己、或还没定负责人，都不补 —— 自己审自己无意义，谁做还不知道时更不该替人决定。
    #[test]
    fn no_reviewer_when_assignee_is_self_or_absent() {
        let me = uuid();
        assert_eq!(default_reviewer_id(me, Some(me), None), None);
        assert_eq!(default_reviewer_id(me, None, None), None);
    }
}
