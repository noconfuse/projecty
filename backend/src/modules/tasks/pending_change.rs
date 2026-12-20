//! L2 高危变更审批（pending_change）：面向「无人值守 Agent」场景的兜底人工闸门。
//!
//! 触发条件（见 `service::update_inner`）：**API Key 开了「高危变更需审批」开关**
//! （`api_keys.require_approval_for_high_risk`，即无人值守 key）且本次 update diff
//! 命中高危字段（`HIGH_RISK_APPROVAL_FIELDS`）。触发后变更**不落库**，改挂一张
//! 待审批单，原始请求载荷（含 double_option 语义）原样存入 `payload`，
//! 批准时反序列化重放（`service::update_inner(..., bypass_approval=true)`）。
//!
//! 审批人 = 发起 Key 的属主 + 项目「负责人」（project_members.role = manager）。
//! 审批接口仅 Web 会话可达（routes 用 SessionUser）——API Key 不能自批自审。
//! 冲突判定是**字段级**的（2026-10-25）：挂单时存 `fields` + `base_values`，批准时逐字段比
//! 「当前值 vs 基线」，只有同一字段被别人改过才 409；无关字段的改动不再连坐。同一任务上字段
//! 重叠的新单会立即把旧单置为 `superseded`（Agent 连改几次排期不会堆出一串互相打架的单）。
//! 迁移前挂的老单没有字段基线，仍按整行 `updated_at` 快照判定。
//! 过期：7 天，批准时惰性标记 expired（无后台清扫），列表对 pending+过期直显已过期。
//! 删除：所属项目 / 任务被逻辑删除时同事务置为 `cancelled`（已作废），不再出现在审批队列里。

use chrono::{DateTime, Duration, Utc};
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use projecty_entity::{notifications, pending_changes, project_members, projects, task_periods, tasks, users};

use super::service::{TaskError, TaskView, UpdateTaskRequest};
use crate::domain::permissions::SystemRole;
use crate::http::extractors::{CurrentUser, RequestSource, UserType};
use crate::modules::audit::service::{DiffDisplayItem, build_change_receipt};
use crate::modules::notifications::service as notification_service;

/// 触发审批闸的高危字段（即「改负责人 / 改评审人 / 改排期 / 改预估」）。
///
/// ⚠️ `reviewer_id` 必须在内：把评审人改成自己 = 自己干、自己审，是绕过验收最短的一条路
///    （2026-10-18 用户：「这个闸评审人没有拦的话，需要拦」）。
pub const HIGH_RISK_APPROVAL_FIELDS: &[&str] = &["assignee_id", "reviewer_id", "start_at", "due_at", "estimated_hours"];

const PENDING_CHANGE_TTL_DAYS: i64 = 7;
/// list 单次返回上限（审批中心是操作界面，不需要深分页）。
const LIST_LIMIT: u64 = 200;

const CHANGE_TYPE_TASK_UPDATE: &str = "task_update";
const STATUS_PENDING: &str = "pending";
const STATUS_APPROVED: &str = "approved";
const STATUS_REJECTED: &str = "rejected";
const STATUS_EXPIRED: &str = "expired";
/// 被同一任务上**字段有重叠**的新审批单取代 —— 新单已带上更新的基线，旧单再批会拿旧值覆盖。
const STATUS_SUPERSEDED: &str = "superseded";
/// 所属项目 / 任务被（逻辑）删除 —— 审批对象没了，单子立即作废。
///
/// 与 `superseded` 分开：后者是「被更新的意图取代」，恢复项目时也不该复活；
/// 但文案与筛选都不同（审批队列里表现为「已作废」，并带删除原因备注）。
const STATUS_CANCELLED: &str = "cancelled";

fn field_label(field: &str) -> String {
    match field {
        "assignee_id" => "负责人".to_owned(),
        "reviewer_id" => "评审人".to_owned(),
        "start_at" => "开始日期".to_owned(),
        "due_at" => "截止日期".to_owned(),
        "estimated_hours" => "预估工时".to_owned(),
        "title" => "标题".to_owned(),
        "description" => "描述".to_owned(),
        "priority" => "优先级".to_owned(),
        "task_type" => "类型".to_owned(),
        "resolution" => "关闭结论".to_owned(),
        "milestone_id" => "里程碑".to_owned(),
        "parent_task_id" => "父任务".to_owned(),
        "period_ids" => "周期".to_owned(),
        other => other.to_owned(),
    }
}

/// 挂单时的字段级基线：`diff` 里出现的每个 key → 任务旧快照里的值。
fn base_values_of(diff: &Map<String, Value>, old: &Value) -> Map<String, Value> {
    let mut base = Map::new();
    for key in diff.keys() {
        base.insert(key.clone(), old.get(key).cloned().unwrap_or(Value::Null));
    }
    base
}

/// 旧单与新单是否触及同一字段。迁移前挂的单没有字段快照（空数组）⇒ 视为重叠：
/// 它按整行快照判定，新单一旦生效它必然作废。
fn fields_overlap(row_fields: &Value, fields: &[String]) -> bool {
    let row_fields: Vec<String> = serde_json::from_value(row_fields.clone()).unwrap_or_default();
    row_fields.is_empty() || row_fields.iter().any(|f| fields.contains(f))
}

/// 把同一任务上仍待审批、且字段有重叠的旧单标记为 superseded。
async fn supersede_overlapping<C: ConnectionTrait>(
    conn: &C,
    task_id: Uuid,
    fields: &[String],
    except_id: Option<Uuid>,
    resolver_user_id: Option<Uuid>,
    note: &str,
    now: DateTime<Utc>,
) -> Result<(), TaskError> {
    let rows = pending_changes::Entity::find()
        .filter(pending_changes::Column::TaskId.eq(task_id))
        .filter(pending_changes::Column::Status.eq(STATUS_PENDING))
        .all(conn)
        .await?;
    for row in rows {
        if Some(row.id) == except_id || !fields_overlap(&row.fields, fields) {
            continue;
        }
        let mut active: pending_changes::ActiveModel = row.into();
        active.status = Set(STATUS_SUPERSEDED.to_owned());
        active.resolver_user_id = Set(resolver_user_id);
        active.resolved_at = Set(Some(now));
        active.resolution_note = Set(Some(note.to_owned()));
        active.update(conn).await?;
    }
    Ok(())
}

/// 把一批待审批单置为「已作废」（删除项目/任务时调用；不碰已处理过的单）。
async fn cancel_rows<C: ConnectionTrait>(conn: &C, rows: Vec<pending_changes::Model>, resolver_user_id: Option<Uuid>, note: &str, now: DateTime<Utc>) -> Result<(), sea_orm::DbErr> {
    for row in rows {
        let mut active: pending_changes::ActiveModel = row.into();
        active.status = Set(STATUS_CANCELLED.to_owned());
        active.resolver_user_id = Set(resolver_user_id);
        active.resolved_at = Set(Some(now));
        active.resolution_note = Set(Some(note.to_owned()));
        active.update(conn).await?;
    }
    Ok(())
}

/// 项目被逻辑删除：该项目下所有待审批单作废。
///
/// 必须与删除同事务调用 —— 否则会留下「项目已删、单子还 pending」的窗口期：
/// 那份单既批不了（重放会因项目不存在失败），又赖在审批队列里。
pub async fn cancel_for_project<C: ConnectionTrait>(conn: &C, project_id: Uuid, resolver_user_id: Option<Uuid>, note: &str, now: DateTime<Utc>) -> Result<(), sea_orm::DbErr> {
    let rows = pending_changes::Entity::find()
        .filter(pending_changes::Column::ProjectId.eq(project_id))
        .filter(pending_changes::Column::Status.eq(STATUS_PENDING))
        .all(conn)
        .await?;
    cancel_rows(conn, rows, resolver_user_id, note, now).await
}

/// 任务被逻辑删除：只作废挂在这条任务上的待审批单。
pub async fn cancel_for_task<C: ConnectionTrait>(conn: &C, task_id: Uuid, resolver_user_id: Option<Uuid>, note: &str, now: DateTime<Utc>) -> Result<(), sea_orm::DbErr> {
    let rows = pending_changes::Entity::find()
        .filter(pending_changes::Column::TaskId.eq(task_id))
        .filter(pending_changes::Column::Status.eq(STATUS_PENDING))
        .all(conn)
        .await?;
    cancel_rows(conn, rows, resolver_user_id, note, now).await
}

/// 任务的当前值快照（只比字段级冲突用）：tasks 行 + period_ids（不是表列，单独查）。
async fn current_values(db: &DatabaseConnection, task: &tasks::Model, fields: &[String]) -> Result<Map<String, Value>, TaskError> {
    let mut current = match serde_json::to_value(task)? {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    if fields.iter().any(|f| f == "period_ids") {
        let ids: Vec<Uuid> = task_periods::Entity::find()
            .filter(task_periods::Column::TaskId.eq(task.id))
            .all(db)
            .await?
            .into_iter()
            .map(|link| link.period_id)
            .collect();
        current.insert("period_ids".to_owned(), serde_json::json!(ids));
    }
    Ok(current)
}

/// 周期数组是集合语义（数据库返回顺序不保证），其余字段直接比 JSON 值。
fn same_value(field: &str, base: Option<&Value>, current: Option<&Value>) -> bool {
    let (Some(base), Some(current)) = (base, current) else {
        return false;
    };
    if field == "period_ids" {
        let set = |value: &Value| -> std::collections::BTreeSet<String> { value.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default() };
        return set(base) == set(current);
    }
    base == current
}

/// 嵌在 TaskView 上的「本次变更被审批闸拦下」摘要（L2 触发时 update 响应携带）。
#[derive(Debug, Serialize, Clone)]
pub struct PendingChangeSummary {
    pub id: Uuid,
    pub status: String,
    /// 命中的高危字段中文标签（如 ["负责人", "截止日期"]）。
    pub risk_fields: Vec<String>,
    pub items: Vec<DiffDisplayItem>,
    pub expires_at: DateTime<Utc>,
}

/// 审批中心列表/审批操作出参。
#[derive(Debug, Serialize)]
pub struct PendingChangeView {
    pub id: Uuid,
    pub task_id: Uuid,
    pub task_key: String,
    pub task_title: String,
    pub project_id: Uuid,
    pub project_key: String,
    pub requester_id: Uuid,
    pub requester_name: String,
    pub risk_fields: Vec<String>,
    /// 本次 diff 的全部字段 key（审批按这些字段逐项判冲突）。
    pub fields: Vec<String>,
    /// 挂单后**同一个字段**又被改过的中文标签；非空 ⇒ 批准必然 409。
    pub conflict_fields: Vec<String>,
    /// 迁移前挂的老单没有字段级基线，任务整行被改过 ⇒ 旧快照作废（批准必然 409）。
    pub stale_snapshot: bool,
    pub items: Vec<DiffDisplayItem>,
    /// 原始 UpdateTaskRequest（含 `start_at` / `due_at` 等结构值）—— 排期影响模拟要
    /// 用精确的目标日期，从 `items` 的中文展示串里反解不可靠。
    pub request_payload: Value,
    pub status: String,
    pub resolution_note: Option<String>,
    pub resolver_name: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct ListPendingChangesQuery {
    /// 默认只列待审批；传 "all" 列全部状态。
    pub status: Option<String>,
    /// 按任务 ID 过滤（2026-10-25：右侧活动 tab 查某一轮的高危变更）。
    #[serde(default)]
    pub task_id: Option<Uuid>,
    /// 按任务 key 过滤（如 PROJ-1），与 task_id 二选一。
    #[serde(default)]
    pub task_key: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ResolvePendingChangeRequest {
    pub note: Option<String>,
}

// ---------------------------------------------------------------------------
// submit：挂审批单（service::update_inner 审批闸调用）
// ---------------------------------------------------------------------------

pub async fn submit(db: &DatabaseConnection, current_user: &CurrentUser, task: &tasks::Model, request_payload: Value, diff: Map<String, Value>, old: Value) -> Result<TaskView, TaskError> {
    let risk_fields: Vec<String> = diff.keys().filter(|k| HIGH_RISK_APPROVAL_FIELDS.contains(&k.as_str())).map(|k| field_label(k)).collect();
    let fields: Vec<String> = diff.keys().cloned().collect();
    let base_values = base_values_of(&diff, &old);
    let items = build_change_receipt(db, &diff, &old).await?;
    let now = Utc::now();
    let expires_at = now + Duration::days(PENDING_CHANGE_TTL_DAYS);
    let change_id = Uuid::new_v4();

    let actor_name = notification_service::display_name_of(db, current_user.user_id).await?;
    let summary = format!("{actor_name} 通过 API 发起 {}「{}」的高危变更（{}），待审批", task.task_key, task.title, risk_fields.join("、"),);
    let project_key = projects::Entity::find_by_id(task.project_id).one(db).await?.map(|p| p.project_key).unwrap_or_default();

    // 审批人 = key 属主（= requester 本人，无人值守时正是要被叫醒的人）+ 项目负责人。
    // 仿 notify_parent_ready 直插：**不排除操作者**。
    let mut recipients = vec![current_user.user_id];
    for id in manager_user_ids(db, task.project_id).await? {
        if !recipients.contains(&id) {
            recipients.push(id);
        }
    }

    let txn = db.begin().await?;
    pending_changes::ActiveModel {
        id: Set(change_id),
        change_type: Set(CHANGE_TYPE_TASK_UPDATE.to_owned()),
        task_id: Set(task.id),
        project_id: Set(task.project_id),
        requester_user_id: Set(current_user.user_id),
        api_key_id: Set(current_user.api_key_id),
        request_source: Set(current_user.request_source.as_str().to_owned()),
        payload: Set(request_payload),
        readable_items: Set(serde_json::to_value(&items)?),
        risk_fields: Set(serde_json::to_value(&risk_fields)?),
        fields: Set(serde_json::to_value(&fields)?),
        base_values: Set(Value::Object(base_values)),
        task_updated_at: Set(task.updated_at),
        status: Set(STATUS_PENDING.to_owned()),
        resolver_user_id: Set(None),
        resolved_at: Set(None),
        resolution_note: Set(None),
        expires_at: Set(expires_at),
        created_at: Set(now),
    }
    .insert(&txn)
    .await?;
    // 同一任务上字段有重叠的旧单立即作废：新单的基线更新，旧单再批会拿过期的旧值覆盖。
    supersede_overlapping(&txn, task.id, &fields, Some(change_id), None, "被同一任务上字段重叠的新审批单取代，未生效", now).await?;

    for recipient_id in &recipients {
        notifications::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(*recipient_id),
            r#type: Set(notification_service::KIND_CHANGE_APPROVAL_REQUESTED.to_owned()),
            actor_name: Set(actor_name.clone()),
            task_key: Set(Some(task.task_key.clone())),
            project_key: Set(Some(project_key.clone())),
            wiki_id: Set(None),
            log_id: Set(None),
            summary: Set(summary.clone()),
            risk_level: Set(None),
            recipient_role: Set(Some(notification_service::recipient_role_of(task, *recipient_id).to_owned())),
            read_at: Set(None),
            created_at: Set(now),
        }
        .insert(&txn)
        .await?;
    }
    // 邮件外发：跟随站内范围，失败静默（旁路不拖垮主流程）。
    let _ = crate::modules::email::service::enqueue_email(
        &txn,
        &recipients,
        crate::modules::email::service::KIND_CHANGE_APPROVAL_REQUESTED,
        Some(project_key.as_str()),
        Some(task.task_key.as_str()),
        None,
        &summary,
        now,
    )
    .await;

    super::service::write_task_log(
        &txn,
        current_user,
        task,
        "update_pending_approval",
        format!("发起高危变更，待审批：{}", task.task_key),
        serde_json::Value::Object(diff),
        Some(old),
        None,
    )
    .await?;
    txn.commit().await?;

    let mut views = vec![TaskView::from(task.clone())];
    super::service::hydrate_views(db, &mut views).await?;
    let mut view = views.into_iter().next().unwrap_or_else(|| TaskView::from(task.clone()));
    view.pending_change = Some(PendingChangeSummary {
        id: change_id,
        status: STATUS_PENDING.to_owned(),
        risk_fields,
        items,
        expires_at,
    });
    Ok(view)
}

// ---------------------------------------------------------------------------
// 审批中心查询
// ---------------------------------------------------------------------------

/// 我可审批/可见的单据：超管全量；否则「我发起的」∪「我管理的项目的」。
pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, query: ListPendingChangesQuery) -> Result<Vec<PendingChangeView>, TaskError> {
    let mut cond = Condition::all();
    if !current_user.system_role.is_super_admin() {
        let managed = managed_project_ids(db, current_user.user_id).await?;
        cond = cond.add(
            Condition::any()
                .add(pending_changes::Column::RequesterUserId.eq(current_user.user_id))
                .add(pending_changes::Column::ProjectId.is_in(managed)),
        );
    }
    // 按任务 ID 或 key 过滤（2026-10-25：右侧活动 tab 查某一轮的高危变更）。
    //
    // `task_key` 支持逗号分隔的多个 key（一轮可能动了好几个任务）；key 都不存在 ⇒
    // 返回空列表（不报错，避免前端看到 404）。
    if let Some(tid) = query.task_id {
        cond = cond.add(pending_changes::Column::TaskId.eq(tid));
    } else if let Some(ref tkey) = query.task_key {
        let keys: Vec<&str> = tkey.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let tids = tasks::Entity::find()
            .filter(tasks::Column::TaskKey.is_in(keys))
            .select_only()
            .column(tasks::Column::Id)
            .into_tuple::<Uuid>()
            .all(db)
            .await?;
        if tids.is_empty() {
            return Ok(Vec::new());
        }
        cond = cond.add(pending_changes::Column::TaskId.is_in(tids));
    }
    let status_filter = query.status.clone();
    match status_filter.as_deref() {
        Some("all") => {}
        Some(status) => cond = cond.add(pending_changes::Column::Status.eq(status)),
        None => cond = cond.add(pending_changes::Column::Status.eq(STATUS_PENDING)),
    }
    let rows = pending_changes::Entity::find()
        .filter(cond)
        .order_by_desc(pending_changes::Column::CreatedAt)
        .limit(LIST_LIMIT)
        .all(db)
        .await?;
    let mut views = to_views(db, rows).await?;
    // 项目/任务被删除的单在 to_views 里按「已作废」重标。删除动作会顺带把它们写成
    // cancelled（存量老数据没有），但 SQL 仍按 status=pending 捞得到 —— 这里兜底：
    // 非「全部」视角一律不显示，免得审批队列里还挂着一堆点不动的卡。
    if status_filter.as_deref() != Some("all") {
        views.retain(|view| view.status != STATUS_CANCELLED);
    }
    Ok(views)
}

/// 单条查询：可见性与 list 一致（发起人 / 项目 manager / 超管）。
/// 与审批端点不同，本查询对 API Key 开放——无人值守的 Agent 需要轮询自己的单据是否已被处理；
/// 但审批动作仍仅 Web 会话可达，key 无法自批自审。
pub async fn get(db: &DatabaseConnection, current_user: &CurrentUser, change_id: Uuid) -> Result<PendingChangeView, TaskError> {
    let row = pending_changes::Entity::find_by_id(change_id).one(db).await?.ok_or_else(|| TaskError::NotFound)?;
    if !can_moderate(db, current_user, &row).await? {
        return Err(TaskError::Forbidden);
    }
    Ok(to_views(db, vec![row]).await?.into_iter().next().expect("单条视图"))
}

async fn manager_user_ids(db: &DatabaseConnection, project_id: Uuid) -> Result<Vec<Uuid>, TaskError> {
    Ok(project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project_id))
        .filter(project_members::Column::Role.eq("manager"))
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.user_id)
        .collect())
}

async fn managed_project_ids(db: &DatabaseConnection, user_id: Uuid) -> Result<Vec<Uuid>, TaskError> {
    Ok(project_members::Entity::find()
        .filter(project_members::Column::UserId.eq(user_id))
        .filter(project_members::Column::Role.eq("manager"))
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.project_id)
        .collect())
}

async fn can_moderate(db: &DatabaseConnection, current_user: &CurrentUser, row: &pending_changes::Model) -> Result<bool, TaskError> {
    if current_user.system_role.is_super_admin() || row.requester_user_id == current_user.user_id {
        return Ok(true);
    }
    Ok(managed_project_ids(db, current_user.user_id).await?.contains(&row.project_id))
}

async fn to_views(db: &DatabaseConnection, rows: Vec<pending_changes::Model>) -> Result<Vec<PendingChangeView>, TaskError> {
    use std::collections::{HashMap, HashSet};

    let task_ids: HashSet<Uuid> = rows.iter().map(|r| r.task_id).collect();
    let project_ids: HashSet<Uuid> = rows.iter().map(|r| r.project_id).collect();
    let user_ids: HashSet<Uuid> = rows.iter().map(|r| r.requester_user_id).chain(rows.iter().filter_map(|r| r.resolver_user_id)).collect();

    let task_map: HashMap<Uuid, tasks::Model> = tasks::Entity::find()
        .filter(tasks::Column::Id.is_in(task_ids.clone()))
        .all(db)
        .await?
        .into_iter()
        .map(|t| (t.id, t))
        .collect();
    // 周期关联不在 tasks 行里，批量查一次供字段级冲突比对用。
    let mut period_map: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for link in task_periods::Entity::find()
        .filter(task_periods::Column::TaskId.is_in(task_ids.into_iter().collect::<Vec<_>>()))
        .all(db)
        .await?
    {
        period_map.entry(link.task_id).or_default().push(link.period_id);
    }
    let project_map: HashMap<Uuid, projects::Model> = projects::Entity::find()
        .filter(projects::Column::Id.is_in(project_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    let user_map: HashMap<Uuid, String> = users::Entity::find()
        .filter(users::Column::Id.is_in(user_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|u| (u.id, u.display_name))
        .collect();

    Ok(rows
        .into_iter()
        .map(|row| {
            let task = task_map.get(&row.task_id);
            let project = project_map.get(&row.project_id);
            // 删除是终态：所属项目/任务没了 ⇒ 这张单永久作废（已处理过的保持原状态）。
            // 存量 pending 行可能是删除逻辑上线前留下的，同样按已作废展示。
            let target_gone = |deleted_at: &Option<DateTime<Utc>>| deleted_at.is_some();
            let target_cancelled = task.is_none_or(|t| target_gone(&t.deleted_at)) || project.is_none_or(|p| target_gone(&p.deleted_at));
            // 过期惰性标记只在审批时做；列表对「pending 但已过期」直显已过期。
            let status = if row.status == STATUS_PENDING && target_cancelled {
                STATUS_CANCELLED.to_owned()
            } else if row.status == STATUS_PENDING && row.expires_at < Utc::now() {
                STATUS_EXPIRED.to_owned()
            } else {
                row.status.clone()
            };
            let fields: Vec<String> = serde_json::from_value(row.fields.clone()).unwrap_or_default();
            // 失效预警：待审批单的基线字段后来又被改过（或老单整行快照作废）⇒ 批准必然 409。
            let (conflict_fields, stale_snapshot) = if status != STATUS_PENDING {
                (Vec::new(), false)
            } else {
                match task {
                    None => (Vec::new(), false),
                    // 迁移前的老单没有字段级基线，退回整行快照判定。
                    Some(task) if fields.is_empty() => (Vec::new(), task.updated_at != row.task_updated_at),
                    Some(task) => {
                        let base: Map<String, Value> = match &row.base_values {
                            Value::Object(map) => map.clone(),
                            _ => Map::new(),
                        };
                        let mut current = match serde_json::to_value(task) {
                            Ok(Value::Object(map)) => map,
                            _ => Map::new(),
                        };
                        if fields.iter().any(|f| f == "period_ids") {
                            current.insert("period_ids".to_owned(), serde_json::json!(period_map.get(&task.id).cloned().unwrap_or_default()));
                        }
                        let conflicts: Vec<String> = fields
                            .iter()
                            .filter(|field| !same_value(field, base.get(field.as_str()), current.get(field.as_str())))
                            .map(|field| field_label(field))
                            .collect();
                        (conflicts, false)
                    }
                }
            };
            PendingChangeView {
                id: row.id,
                task_id: row.task_id,
                task_key: task.map(|t| t.task_key.clone()).unwrap_or_default(),
                task_title: task.map(|t| t.title.clone()).unwrap_or_default(),
                project_id: row.project_id,
                project_key: project.map(|p| p.project_key.clone()).unwrap_or_default(),
                requester_id: row.requester_user_id,
                requester_name: user_map.get(&row.requester_user_id).cloned().unwrap_or_default(),
                risk_fields: serde_json::from_value(row.risk_fields.clone()).unwrap_or_default(),
                fields,
                conflict_fields,
                stale_snapshot,
                items: serde_json::from_value(row.readable_items.clone()).unwrap_or_default(),
                request_payload: row.payload.clone(),
                status,
                resolution_note: row.resolution_note.clone(),
                resolver_name: row.resolver_user_id.and_then(|id| user_map.get(&id).cloned()),
                resolved_at: row.resolved_at,
                expires_at: row.expires_at,
                created_at: row.created_at,
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------
// approve / reject
// ---------------------------------------------------------------------------

pub async fn approve(db: &DatabaseConnection, current_user: &CurrentUser, change_id: Uuid, note: Option<String>) -> Result<PendingChangeView, TaskError> {
    let row = pending_changes::Entity::find_by_id(change_id).one(db).await?.ok_or(TaskError::NotFound)?;
    if !can_moderate(db, current_user, &row).await? {
        return Err(TaskError::ForbiddenAction("无权审批此变更单".to_owned()));
    }
    if row.status != STATUS_PENDING {
        return Err(TaskError::Conflict("该变更单已处理".to_owned()));
    }
    let now = Utc::now();
    if row.expires_at < now {
        // 惰性过期
        let mut active: pending_changes::ActiveModel = row.clone().into();
        active.status = Set(STATUS_EXPIRED.to_owned());
        active.update(db).await?;
        return Err(TaskError::Conflict("该变更单已过期".to_owned()));
    }

    let task = tasks::Entity::find_by_id(row.task_id).one(db).await?.ok_or(TaskError::NotFound)?;
    let project = projects::Entity::find_by_id(row.project_id).one(db).await?.ok_or(TaskError::NotFound)?;
    // 审批对象被删除 ⇒ 单子没有可生效的目标。删除路径会主动作废（见 cancel_for_*），
    // 这里兜住存量 pending 行与并发窗口：拒批，并顺手把它标记成已作废。
    if task.deleted_at.is_some() || project.deleted_at.is_some() {
        let note = if project.deleted_at.is_some() {
            "所属项目已删除，审批单作废"
        } else {
            "所属任务已删除，审批单作废"
        };
        cancel_rows(db, vec![row], None, note, now).await?;
        return Err(TaskError::Conflict(note.to_owned()));
    }
    let project_key = project.project_key;

    // 重放原始请求。冲突判定按字段：只有**本单要改的字段**在挂单后被改过才拒绝；
    // 无关字段的改动不再连坐（旧实现用整行 updated_at，改个标题就把在途单全废了）。
    let stored_fields: Vec<String> = serde_json::from_value(row.fields.clone()).unwrap_or_default();
    let replay_fields: Vec<String> = if stored_fields.is_empty() {
        // 迁移前的老单没有字段快照：从载荷键近似（仅用于取代判定）。
        row.payload.as_object().map(|o| o.keys().filter(|k| *k != "expected_updated_at").cloned().collect()).unwrap_or_default()
    } else {
        stored_fields.clone()
    };
    let mut request: UpdateTaskRequest = serde_json::from_value(row.payload.clone())?;
    if stored_fields.is_empty() {
        // 老单没有基线值，仍按挂单时刻的整行快照判定。
        if task.updated_at != row.task_updated_at {
            return Err(TaskError::Conflict("任务已变更，旧快照失效，请拒绝本单让 Agent 重发。".to_owned()));
        }
        request.expected_updated_at = Some(row.task_updated_at);
    } else {
        let base: Map<String, Value> = match &row.base_values {
            Value::Object(map) => map.clone(),
            _ => Map::new(),
        };
        let current = current_values(db, &task, &stored_fields).await?;
        let conflicts: Vec<String> = stored_fields
            .iter()
            .filter(|field| !same_value(field, base.get(field.as_str()), current.get(field.as_str())))
            .map(|field| field_label(field))
            .collect();
        if !conflicts.is_empty() {
            return Err(TaskError::Conflict(format!(
                "这些字段在挂单后已被修改（{}），批准会覆盖他人的改动，已阻止。请拒绝本单并让 Agent 重新发起。",
                conflicts.join("、"),
            )));
        }
        // 基线字段都没动 ⇒ 用**当前** updated_at 过乐观锁。
        request.expected_updated_at = Some(task.updated_at);
    }

    // 以发起人身份重放（保留原 request_source / api_key_id 审计链路）。
    let requester = users::Entity::find_by_id(row.requester_user_id).one(db).await?.ok_or(TaskError::NotFound)?;
    let as_requester = CurrentUser {
        user_id: requester.id,
        account: requester.account.clone(),
        system_role: match requester.system_role.as_str() {
            "super_admin" => SystemRole::SuperAdmin,
            _ => SystemRole::User,
        },
        user_type: UserType::from_str(&requester.user_type),
        api_key_id: row.api_key_id,
        api_key_require_approval: true,
        request_source: match row.request_source.as_str() {
            "web" => RequestSource::Web,
            "openapi" => RequestSource::OpenApi,
            "system" => RequestSource::System,
            _ => RequestSource::Mcp,
        },
        audit_ctx: None,
    };
    let resolver_name = notification_service::display_name_of(db, current_user.user_id).await?;

    super::service::update_inner(db, &as_requester, &task.task_key, request, true).await.map_err(|e| match e {
        TaskError::VersionConflict(_) => TaskError::Conflict("任务已变更，旧快照失效，请拒绝本单让 Agent 重发。".to_owned()),
        other => other,
    })?;

    let txn = db.begin().await?;
    let mut active: pending_changes::ActiveModel = row.clone().into();
    active.status = Set(STATUS_APPROVED.to_owned());
    active.resolver_user_id = Set(Some(current_user.user_id));
    active.resolved_at = Set(Some(now));
    active.resolution_note = Set(note.clone());
    // 用 update 返回的模型构造视图 —— 旧的 `row` 还停在 pending，返回出去会让前端/轮询
    // 看到「刚批准却仍是待审批」。
    let resolved = active.update(&txn).await?;
    // 同一任务上字段重叠的其他待审批单随之作废（它们凭的基线已被这次落库覆盖）。
    supersede_overlapping(
        &txn,
        row.task_id,
        &replay_fields,
        Some(row.id),
        Some(current_user.user_id),
        "同一任务的另一张审批单已批准，本单字段已被覆盖，未生效",
        now,
    )
    .await?;
    super::service::write_task_log(
        &txn,
        current_user,
        &task,
        "pending_change_approved",
        format!("批准高危变更，已生效：{}", task.task_key),
        serde_json::json!({ "pending_change_id": change_id }),
        None,
        None,
    )
    .await?;
    notification_service::notify(
        &txn,
        &[row.requester_user_id],
        current_user,
        &resolver_name,
        &task,
        &project_key,
        notification_service::KIND_CHANGE_APPROVED,
        format!("{resolver_name} 批准了对 {}「{}」的高危变更，已生效", task.task_key, task.title),
    )
    .await?;
    txn.commit().await?;

    let views = to_views(db, vec![resolved]).await?;
    views.into_iter().next().ok_or(TaskError::NotFound)
}

pub async fn reject(db: &DatabaseConnection, current_user: &CurrentUser, change_id: Uuid, note: Option<String>) -> Result<PendingChangeView, TaskError> {
    let row = pending_changes::Entity::find_by_id(change_id).one(db).await?.ok_or(TaskError::NotFound)?;
    if !can_moderate(db, current_user, &row).await? {
        return Err(TaskError::ForbiddenAction("无权审批此变更单".to_owned()));
    }
    if row.status != STATUS_PENDING {
        return Err(TaskError::Conflict("该变更单已处理".to_owned()));
    }
    let now = Utc::now();

    let task = tasks::Entity::find_by_id(row.task_id).one(db).await?;
    let project_key = match &task {
        Some(t) => projects::Entity::find_by_id(t.project_id).one(db).await?.map(|p| p.project_key).unwrap_or_default(),
        None => String::new(),
    };
    let resolver_name = notification_service::display_name_of(db, current_user.user_id).await?;

    let txn = db.begin().await?;
    let mut active: pending_changes::ActiveModel = row.clone().into();
    active.status = Set(STATUS_REJECTED.to_owned());
    active.resolver_user_id = Set(Some(current_user.user_id));
    active.resolved_at = Set(Some(now));
    active.resolution_note = Set(note.clone());
    let resolved = active.update(&txn).await?;
    if let Some(task) = &task {
        super::service::write_task_log(
            &txn,
            current_user,
            task,
            "pending_change_rejected",
            format!("拒绝高危变更：{}", task.task_key),
            serde_json::json!({ "pending_change_id": change_id }),
            None,
            None,
        )
        .await?;
        let mut text = format!("{resolver_name} 拒绝了你对 {}「{}」的高危变更", task.task_key, task.title);
        if let Some(note) = &note {
            text.push_str(&format!("：{note}"));
        }
        notification_service::notify(
            &txn,
            &[row.requester_user_id],
            current_user,
            &resolver_name,
            task,
            &project_key,
            notification_service::KIND_CHANGE_REJECTED,
            text,
        )
        .await?;
    }
    txn.commit().await?;

    let views = to_views(db, vec![resolved]).await?;
    views.into_iter().next().ok_or(TaskError::NotFound)
}
