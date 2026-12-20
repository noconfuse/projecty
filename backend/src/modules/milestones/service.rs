//! 项目状态排序和里程碑的应用服务。
use chrono::{DateTime, NaiveDate, Utc};
use projecty_entity::{milestones, project_members, project_statuses, projects, tasks, users};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, Statement,
    TransactionTrait, Value,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

use crate::{
    application::{authz, optimistic_lock},
    http::extractors::CurrentUser,
    modules::notifications::service as notification_service,
    modules::tasks::service::user_can_read_project,
};

#[derive(Debug, thiserror::Error)]
pub enum MilestoneError {
    #[error("项目或里程碑不存在")]
    NotFound,
    #[error("没有项目管理权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    /// 乐观锁：请求基于旧版本，或未携带版本条件（docs/21 D5）。
    #[error("{0}")]
    VersionConflict(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("数据序列化错误：{0}")]
    Serialization(#[from] serde_json::Error),
}

/// 把乐观锁失败映射成里程碑错误（docs/21 第 4 层）。
fn map_lock_error(error: optimistic_lock::LockError) -> MilestoneError {
    match error {
        optimistic_lock::LockError::NotFound => MilestoneError::NotFound,
        optimistic_lock::LockError::Missing => MilestoneError::VersionConflict("缺少版本条件：请先读取最新数据，把 updated_at 原样作为 expected_updated_at 传回".to_owned()),
        optimistic_lock::LockError::Conflict => MilestoneError::VersionConflict("数据已被他人修改，请重新读取后重试".to_owned()),
        optimistic_lock::LockError::Database(error) => MilestoneError::Database(error),
    }
}

#[derive(Debug, Serialize)]
pub struct ProjectStatusView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub category: String,
    pub sort_order: i32,
    pub is_default: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
#[derive(Debug, Serialize)]
pub struct MilestoneView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub due_date: Option<NaiveDate>,
    /// 里程碑负责人 ID (NULL 时 fallback 到项目负责人)
    pub owner_user_id: Option<Uuid>,
    /// 已解析的 owner 显示名, 方便前端直接展示
    pub owner_name: Option<String>,
    /// 由关联任务完成度派生（`is_reached_from_stats`），不读数据库里已废弃的列。
    pub is_reached: bool,
    pub task_total: i64,
    pub task_done: i64,
    /// 进度百分比 0-100, 无任务时 0
    pub progress_percent: i32,
    /// 自动计算的交付状态: reached(已达成) / on_track(正常) / at_risk(有风险) / delayed(延误) / no_due_date(无截止)
    pub computed_status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}
#[derive(Debug, Serialize)]
pub struct MilestoneListResponse {
    pub items: Vec<MilestoneView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}
#[derive(Debug, Deserialize)]
pub struct StatusOrderRequest {
    pub status_ids: Vec<Uuid>,
}
#[derive(Debug, Deserialize)]
pub struct CreateStatusRequest {
    pub name: String,
    pub category: String,
}
#[derive(Debug, Deserialize)]
pub struct UpdateStatusRequest {
    pub name: Option<String>,
    pub category: Option<String>,
    /// 乐观锁：请求方读到的 `updated_at`，原样回传（docs/21 D4）。
    #[serde(default)]
    pub expected_updated_at: Option<DateTime<Utc>>,
}
#[derive(Debug, Deserialize)]
pub struct CreateMilestoneRequest {
    pub name: String,
    pub due_date: Option<NaiveDate>,
    /// 里程碑负责人; NULL 时后端不填 (后续 list 时 fallback 到项目负责人)
    pub owner_user_id: Option<Uuid>,
}
#[derive(Debug, Deserialize)]
pub struct UpdateMilestoneRequest {
    pub name: Option<String>,
    pub due_date: Option<NaiveDate>,
    /// ⚠️ 已禁用（2026-11-10）：达成完全由关联任务自动判定，服务端是唯一判定方。
    /// 字段保留只是为了让旧客户端收到明确的 400，而不是被 serde 静默忽略后「点了没反应」。
    pub is_reached: Option<bool>,
    pub owner_user_id: Option<Option<Uuid>>,
    /// 乐观锁：请求方读到的 `updated_at`，原样回传（docs/21 D4）。
    #[serde(default)]
    pub expected_updated_at: Option<DateTime<Utc>>,
}
#[derive(Debug, Deserialize)]
pub struct DeleteMilestoneRequest {
    pub reason: Option<String>,
}

pub async fn list_statuses(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<Vec<ProjectStatusView>, MilestoneError> {
    let project = find_project(db, project_key).await?;
    if !user_can_read_project(db, current_user, project.id).await? {
        return Err(MilestoneError::Forbidden);
    }
    Ok(project_statuses::Entity::find()
        .filter(project_statuses::Column::ProjectId.eq(project.id))
        .order_by_asc(project_statuses::Column::SortOrder)
        .order_by_asc(project_statuses::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(Into::into)
        .collect())
}

pub async fn reorder_statuses(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: StatusOrderRequest) -> Result<Vec<ProjectStatusView>, MilestoneError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let statuses = project_statuses::Entity::find().filter(project_statuses::Column::ProjectId.eq(project.id)).all(db).await?;
    if statuses.len() != request.status_ids.len() || statuses.iter().any(|s| !request.status_ids.contains(&s.id)) {
        return Err(MilestoneError::InvalidInput("状态排序必须包含当前项目的全部状态，且不能重复".to_owned()));
    }
    let txn = db.begin().await?;
    for (index, id) in request.status_ids.iter().enumerate() {
        let model = statuses.iter().find(|s| s.id == *id).ok_or_else(|| MilestoneError::InvalidInput("状态不存在".to_owned()))?;
        let mut active: project_statuses::ActiveModel = model.clone().into();
        active.sort_order = Set(index as i32);
        active.update(&txn).await?;
    }
    write_log(
        &txn,
        current_user,
        Some(project.id),
        None,
        "status_reordered",
        "重新排列项目任务状态".to_owned(),
        json!({"status_ids": request.status_ids}),
        None,
    )
    .await?;
    txn.commit().await?;
    list_statuses(db, current_user, project_key).await
}

/// 状态类别白名单:与看板列渲染(due_soon/完成判定等)共用语义,不允许自由文本。
const STATUS_CATEGORIES: [&str; 5] = ["todo", "active", "review", "done", "canceled"];

pub async fn create_status(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: CreateStatusRequest) -> Result<ProjectStatusView, MilestoneError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let name = required_status_name(&request.name)?;
    let category = valid_status_category(&request.category)?;
    ensure_unique_status_name(db, project.id, &name, None).await?;
    let next_order = project_statuses::Entity::find()
        .filter(project_statuses::Column::ProjectId.eq(project.id))
        .order_by_desc(project_statuses::Column::SortOrder)
        .one(db)
        .await?
        .map(|s| s.sort_order + 1)
        .unwrap_or(0);
    let txn = db.begin().await?;
    let status = project_statuses::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(project.id),
        name: Set(name.clone()),
        category: Set(category.clone()),
        sort_order: Set(next_order),
        is_default: Set(false),
        created_at: Set(Utc::now()),
        updated_at: Set(Utc::now()),
    }
    .insert(&txn)
    .await?;
    write_log(
        &txn,
        current_user,
        Some(project.id),
        None,
        "status_created",
        format!("新增任务状态「{name}」"),
        json!({"name": name, "category": category}),
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(status.into())
}

pub async fn update_status(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, status_id: Uuid, request: UpdateStatusRequest) -> Result<ProjectStatusView, MilestoneError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let status = find_status(db, project.id, status_id).await?;
    let new_name = request.name.as_deref().map(required_status_name).transpose()?;
    let new_category = request.category.as_deref().map(valid_status_category).transpose()?;
    if new_name.is_none() && new_category.is_none() {
        return Err(MilestoneError::InvalidInput("没有需要更新的字段".to_owned()));
    }
    if let Some(name) = &new_name {
        if *name != status.name {
            ensure_unique_status_name(db, project.id, name, Some(status.id)).await?;
        }
    }
    let before = json!({"name": status.name, "category": status.category});
    let mut active: project_statuses::ActiveModel = status.into();
    if let Some(name) = new_name {
        active.name = Set(name);
    }
    if let Some(category) = new_category {
        active.category = Set(category);
    }
    active.updated_at = Set(Utc::now());
    let txn = db.begin().await?;
    // 乐观锁：请求基于旧版本时拒绝覆盖（docs/21 第 4 层）。
    optimistic_lock::lock_and_check(&txn, project_statuses::Entity::find_by_id(status_id), request.expected_updated_at)
        .await
        .map_err(map_lock_error)?;
    let updated = active.update(&txn).await?;
    write_log(
        &txn,
        current_user,
        Some(project.id),
        None,
        "status_updated",
        format!("更新任务状态「{}」", updated.name),
        json!({"before": before, "after": {"name": updated.name, "category": updated.category}}),
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(updated.into())
}

pub async fn delete_status(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, status_id: Uuid) -> Result<Vec<ProjectStatusView>, MilestoneError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let status = find_status(db, project.id, status_id).await?;
    if status.is_default {
        return Err(MilestoneError::InvalidInput("默认状态不能删除".to_owned()));
    }
    let total = project_statuses::Entity::find().filter(project_statuses::Column::ProjectId.eq(project.id)).count(db).await?;
    if total <= 1 {
        return Err(MilestoneError::InvalidInput("项目至少需要保留一个状态".to_owned()));
    }
    let task_count = tasks::Entity::find()
        .filter(tasks::Column::ProjectId.eq(project.id))
        .filter(tasks::Column::StatusId.eq(status.id))
        .filter(tasks::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    if task_count > 0 {
        return Err(MilestoneError::InvalidInput(format!("该状态下还有 {task_count} 个任务，请先移走或删除这些任务")));
    }
    let txn = db.begin().await?;
    project_statuses::Entity::delete_by_id(status.id).exec(&txn).await?;
    write_log(
        &txn,
        current_user,
        Some(project.id),
        None,
        "status_deleted",
        format!("删除任务状态「{}」", status.name),
        json!({"name": status.name, "category": status.category}),
        None,
    )
    .await?;
    txn.commit().await?;
    list_statuses(db, current_user, project_key).await
}

async fn find_status(db: &DatabaseConnection, project_id: Uuid, status_id: Uuid) -> Result<project_statuses::Model, MilestoneError> {
    project_statuses::Entity::find_by_id(status_id)
        .filter(project_statuses::Column::ProjectId.eq(project_id))
        .one(db)
        .await?
        .ok_or(MilestoneError::NotFound)
}

async fn ensure_unique_status_name(db: &DatabaseConnection, project_id: Uuid, name: &str, exclude: Option<Uuid>) -> Result<(), MilestoneError> {
    let mut query = project_statuses::Entity::find()
        .filter(project_statuses::Column::ProjectId.eq(project_id))
        .filter(project_statuses::Column::Name.eq(name));
    if let Some(id) = exclude {
        query = query.filter(project_statuses::Column::Id.ne(id));
    }
    if query.count(db).await? > 0 {
        return Err(MilestoneError::InvalidInput(format!("状态「{name}」已存在")));
    }
    Ok(())
}

fn required_status_name(value: &str) -> Result<String, MilestoneError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(MilestoneError::InvalidInput("状态名称不能为空".to_owned()));
    }
    if value.chars().count() > 40 {
        return Err(MilestoneError::InvalidInput("状态名称不能超过 40 个字符".to_owned()));
    }
    Ok(value.to_owned())
}

fn valid_status_category(value: &str) -> Result<String, MilestoneError> {
    let value = value.trim();
    if !STATUS_CATEGORIES.contains(&value) {
        return Err(MilestoneError::InvalidInput(format!("状态类别必须是 {} 之一", STATUS_CATEGORIES.join("/"))));
    }
    Ok(value.to_owned())
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, page: u64, page_size: u64) -> Result<MilestoneListResponse, MilestoneError> {
    let project = find_project(db, project_key).await?;
    if !user_can_read_project(db, current_user, project.id).await? {
        return Err(MilestoneError::Forbidden);
    }
    let page = page.max(1);
    let page_size = page_size.clamp(1, 100);
    let total = milestones::Entity::find()
        .filter(milestones::Column::ProjectId.eq(project.id))
        .filter(milestones::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    let models = milestones::Entity::find()
        .filter(milestones::Column::ProjectId.eq(project.id))
        .filter(milestones::Column::DeletedAt.is_null())
        .order_by_asc(milestones::Column::DueDate)
        .order_by_desc(milestones::Column::CreatedAt)
        .offset((page - 1) * page_size)
        .limit(page_size + 1)
        .all(db)
        .await?;
    let has_more = models.len() > page_size as usize;
    let models = models.into_iter().take(page_size as usize).collect::<Vec<_>>();
    let stats = milestone_stats_map(db, Some(project.id), None).await?;

    // 查项目负责人作为 owner fallback (role=manager 中最早加入的那个)
    let fallback_owner_user_id = project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project.id))
        .filter(project_members::Column::Role.eq("manager"))
        .filter(project_members::Column::RevokedAt.is_null())
        .order_by_asc(project_members::Column::CreatedAt)
        .one(db)
        .await?
        .map(|m| m.user_id);

    // 收集所有需要查名的 user_id
    let mut owner_ids: Vec<Uuid> = models.iter().filter_map(|m| m.owner_user_id).collect();
    if let Some(uid) = fallback_owner_user_id {
        if !owner_ids.contains(&uid) {
            owner_ids.push(uid);
        }
    }
    let owner_names = if owner_ids.is_empty() {
        HashMap::new()
    } else {
        users::Entity::find()
            .filter(users::Column::Id.is_in(owner_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|u| (u.id, u.display_name))
            .collect::<HashMap<_, _>>()
    };

    let items = models
        .into_iter()
        .map(|model| {
            let (task_total, task_done) = stats.get(&model.id).cloned().unwrap_or((0, 0));
            let resolved_owner_id = model.owner_user_id.or(fallback_owner_user_id);
            let owner_name = resolved_owner_id.as_ref().and_then(|id| owner_names.get(id).cloned());
            MilestoneView::from_with_stats(model, task_total, task_done, resolved_owner_id, owner_name)
        })
        .collect();
    Ok(MilestoneListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 里程碑关联任务统计的**唯一口径**：未删除、状态不是「已取消」的任务计入分母，
/// `done` 类计完成。列表 / 单条视图 / 到期巡检 / 排期风险 / 达成通知都走这里，
/// 避免各模块各算一套导致「卡片显示已达成、进度却是 7/8」。
///
/// 排除 canceled 是必需的：已取消任务既不该算待办，也不该永久卡住节点达成。
const MILESTONE_STATS_BASE: &str = "SELECT t.milestone_id AS milestone_id, COUNT(*) AS total, COUNT(*) FILTER (WHERE ps.category = 'done') AS done FROM tasks t JOIN project_statuses ps ON ps.id = t.status_id WHERE t.deleted_at IS NULL AND t.milestone_id IS NOT NULL AND ps.category <> 'canceled'";

#[derive(Debug, FromQueryResult)]
struct MilestoneStatRow {
    milestone_id: Uuid,
    total: i64,
    done: i64,
}

/// `project_id` / `milestone_id` 均可省略；都不传即全库（到期巡检用）。
/// 返回 `DbErr` 而不是 `MilestoneError`，好让 audit 巡检模块直接 `?`。
pub(crate) async fn milestone_stats_map<C: ConnectionTrait>(
    conn: &C,
    project_id: Option<Uuid>,
    milestone_id: Option<Uuid>,
) -> Result<HashMap<Uuid, (i64, i64)>, sea_orm::DbErr> {
    let mut sql = MILESTONE_STATS_BASE.to_owned();
    let mut values: Vec<Value> = Vec::new();
    if let Some(pid) = project_id {
        values.push(pid.into());
        sql.push_str(&format!(" AND t.project_id = ${}", values.len()));
    }
    if let Some(mid) = milestone_id {
        values.push(mid.into());
        sql.push_str(&format!(" AND t.milestone_id = ${}", values.len()));
    }
    sql.push_str(" GROUP BY t.milestone_id");
    let rows = MilestoneStatRow::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values))
        .all(conn)
        .await?;
    Ok(rows.into_iter().map(|r| (r.milestone_id, (r.total, r.done))).collect())
}

/// 达成判定（唯一口径）：有关联任务且全部完成。
///
/// ⚠️ `milestones.is_reached` 列已废弃：达成是任务完成度的**派生值**，不再物化存储。
/// 因此新建 / 改挂 / 删除 / 恢复 / 复制 / 导入任务都不需要单独同步缓存，
/// 也不存在「漏补一条写路径就状态不一致」的问题；列保留仅为兼容旧数据与回滚。
pub fn is_reached_from_stats(task_total: i64, task_done: i64) -> bool {
    task_total > 0 && task_done == task_total
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: CreateMilestoneRequest) -> Result<MilestoneView, MilestoneError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let name = required_name(request.name)?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let model = milestones::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(project.id),
        name: Set(name.clone()),
        due_date: Set(request.due_date),
        owner_user_id: Set(request.owner_user_id),
        // 列保留仅为兼容旧数据 / 回滚；达成判定不再读它（见 is_reached_from_stats）。
        is_reached: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&txn)
    .await?;
    write_log(
        &txn,
        current_user,
        Some(project.id),
        None,
        "milestone_created",
        format!("创建里程碑：{name}"),
        json!({"name": name, "due_date": request.due_date}),
        serde_json::to_value(&model).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(single_milestone_view(db, model).await?)
}

pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, request: UpdateMilestoneRequest) -> Result<MilestoneView, MilestoneError> {
    let model = milestones::Entity::find_by_id(id)
        .filter(milestones::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(MilestoneError::NotFound)?;
    require_manager(db, current_user, model.project_id).await?;
    // 达成是任务完成度的派生值，不再接受任何手动写入（含旧客户端 / 直接调 API）。
    if request.is_reached.is_some() {
        return Err(MilestoneError::InvalidInput("里程碑达成由关联任务自动判定，不支持手动标记".to_owned()));
    }
    let mut active: milestones::ActiveModel = model.clone().into();
    let mut changes = serde_json::Map::new();
    if let Some(name) = request.name {
        let value = required_name(name)?;
        active.name = Set(value.clone());
        changes.insert("name".to_owned(), json!(value));
    }
    if let Some(due_date) = request.due_date {
        active.due_date = Set(Some(due_date));
        changes.insert("due_date".to_owned(), json!(due_date));
    }
    if let Some(owner) = request.owner_user_id {
        active.owner_user_id = Set(owner);
        changes.insert("owner_user_id".to_owned(), json!(owner));
    }
    if changes.is_empty() {
        return Ok(single_milestone_view(db, model).await?);
    }
    active.updated_at = Set(Utc::now());
    let txn = db.begin().await?;
    // 乐观锁：请求基于旧版本时拒绝覆盖（docs/21 第 4 层）。
    optimistic_lock::lock_and_check(&txn, milestones::Entity::find_by_id(id), request.expected_updated_at)
        .await
        .map_err(map_lock_error)?;
    let updated = active.update(&txn).await?;
    write_log(
        &txn,
        current_user,
        Some(model.project_id),
        None,
        "milestone_updated",
        format!("更新里程碑：{}", model.name),
        json!(changes),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(single_milestone_view(db, updated).await?)
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, request: DeleteMilestoneRequest) -> Result<(), MilestoneError> {
    let model = milestones::Entity::find_by_id(id)
        .filter(milestones::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(MilestoneError::NotFound)?;
    require_manager(db, current_user, model.project_id).await?;
    let now = Utc::now();
    let mut active: milestones::ActiveModel = model.clone().into();
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.delete_reason = Set(request.reason.clone());
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    active.update(&txn).await?;
    write_log(
        &txn,
        current_user,
        Some(model.project_id),
        None,
        "milestone_deleted",
        format!("逻辑删除里程碑：{}", model.name),
        json!({"reason": request.reason, "deleted_at": now}),
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

async fn find_project(db: &DatabaseConnection, key: &str) -> Result<projects::Model, MilestoneError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(MilestoneError::NotFound)
}
/// 项目级管理闸门:判定统一走 `authz`,本模块只负责把错误映射成 `MilestoneError`。
async fn require_manager(db: &DatabaseConnection, user: &CurrentUser, project_id: Uuid) -> Result<(), MilestoneError> {
    let role = authz::effective_project_role(db, user.system_role, user.user_id, project_id).await?;
    authz::require_project_manager(role).map_err(|_| MilestoneError::Forbidden)
}
#[allow(clippy::too_many_arguments)]
async fn write_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    project_id: Option<Uuid>,
    task_id: Option<Uuid>,
    action: &str,
    summary: String,
    diff: serde_json::Value,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), MilestoneError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "milestone",
            action: action.to_owned(),
            project_id,
            task_id,
            target_type: "milestone".to_owned(),
            target_id: None,
            summary,
            diff: Some(diff),
            snapshot: None,
            output_snapshot,
            result: None,
        },
    )
    .await?;
    Ok(())
}
fn required_name(value: String) -> Result<String, MilestoneError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(MilestoneError::InvalidInput("里程碑名称不能为空".to_owned()));
    }
    if value.chars().count() > 160 {
        return Err(MilestoneError::InvalidInput("里程碑名称不能超过 160 个字符".to_owned()));
    }
    Ok(value.to_owned())
}
impl From<project_statuses::Model> for ProjectStatusView {
    fn from(v: project_statuses::Model) -> Self {
        Self {
            id: v.id,
            project_id: v.project_id,
            name: v.name,
            category: v.category,
            sort_order: v.sort_order,
            is_default: v.is_default,
            created_at: v.created_at,
            updated_at: v.updated_at,
        }
    }
}
impl MilestoneView {
    fn from_with_stats(v: milestones::Model, task_total: i64, task_done: i64, owner_user_id: Option<Uuid>, owner_name: Option<String>) -> Self {
        let progress_percent = if task_total > 0 { ((task_done as f64 / task_total as f64) * 100.0) as i32 } else { 0 };
        let is_reached = is_reached_from_stats(task_total, task_done);
        let computed_status = compute_milestone_status(is_reached, v.due_date, progress_percent, task_total);
        Self {
            id: v.id,
            project_id: v.project_id,
            name: v.name,
            due_date: v.due_date,
            owner_user_id,
            owner_name,
            is_reached,
            task_total,
            task_done,
            progress_percent,
            computed_status,
            created_at: v.created_at,
            updated_at: v.updated_at,
            deleted_at: v.deleted_at,
        }
    }
}

/// 单条里程碑视图:create / update 的返回必须与 `list` 同源 —— 任务进度、达成判定、
/// 负责人 fallback、状态判定都要重算。曾因这里硬编码 (0, 0),前端拿到残缺响应
/// 覆盖列表项 ⇒ 进度立刻归零、任务数变 0/0,重新 list(切 tab)才恢复。
async fn single_milestone_view(db: &DatabaseConnection, v: milestones::Model) -> Result<MilestoneView, MilestoneError> {
    let (task_total, task_done) = milestone_stats_map(db, None, Some(v.id)).await?.get(&v.id).copied().unwrap_or((0, 0));
    let owner_user_id = match v.owner_user_id {
        Some(id) => Some(id),
        None => project_members::Entity::find()
            .filter(project_members::Column::ProjectId.eq(v.project_id))
            .filter(project_members::Column::Role.eq("manager"))
            .filter(project_members::Column::RevokedAt.is_null())
            .order_by_asc(project_members::Column::CreatedAt)
            .one(db)
            .await?
            .map(|m| m.user_id),
    };
    let owner_name = match owner_user_id {
        Some(id) => users::Entity::find()
            .filter(users::Column::Id.eq(id))
            .one(db)
            .await?
            .map(|u| u.display_name),
        None => None,
    };
    Ok(MilestoneView::from_with_stats(v, task_total, task_done, owner_user_id, owner_name))
}

/// 里程碑交付状态规则（达成与否一律由 `is_reached_from_stats` 派生）:
///   no_tasks  —— 没有关联任务，达成与风险都无法判定（也不应报「到期未达成」）
///   reached   —— 全部关联任务完成
///   delayed   —— due_date 已过 + 未完成
///   at_risk   —— due_date 7 天内 + 完成率 < 50%
///   on_track  —— 其余正常
///   no_due_date —— 没设截止日期, 没法判断风险
fn compute_milestone_status(is_reached: bool, due_date: Option<NaiveDate>, progress: i32, task_total: i64) -> String {
    if task_total == 0 {
        return "no_tasks".to_owned();
    }
    if is_reached {
        return "reached".to_owned();
    }
    let Some(due) = due_date else {
        return "no_due_date".to_owned();
    };
    let today = Utc::now().date_naive();
    if due < today {
        return "delayed".to_owned();
    }
    let days_to_due = (due - today).num_days();
    if days_to_due <= 7 && progress < 50 {
        return "at_risk".to_owned();
    }
    "on_track".to_owned()
}

/// 任务状态变更后，判断里程碑是否「刚刚达成」并通知（只在 false → true 那一跳发）。
///
/// 达成不再写库：用变更后的实时统计反推变更前的统计，比较前后判定值即可。
/// `old_category` / `new_category` 让 canceled 出/入分母也能算准。
/// 撤销达成（有任务退出完成类）不通知 —— 那是回退，不是节点；
/// 完成列内部互转也不会重复通知（前后都是已达成）。
pub async fn notify_milestone_reached_on_transition<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    milestone_id: Uuid,
    // 触发者（改动任务状态的人）——达成通知要排除他本人，并记录是谁触发的。
    actor: &CurrentUser,
    old_category: &str,
    new_category: &str,
) -> Result<(), MilestoneError> {
    let stats = milestone_stats_map(conn, None, Some(milestone_id)).await?;
    let (after_total, after_done) = stats.get(&milestone_id).copied().unwrap_or((0, 0));

    let old_in = old_category != "canceled";
    let new_in = new_category != "canceled";
    let before_total = after_total - i64::from(new_in) + i64::from(old_in);
    let before_done = after_done - i64::from(new_in && new_category == "done") + i64::from(old_in && old_category == "done");

    if !is_reached_from_stats(before_total, before_done) && is_reached_from_stats(after_total, after_done) {
        let model = milestones::Entity::find_by_id(milestone_id)
            .filter(milestones::Column::DeletedAt.is_null())
            .one(conn)
            .await?
            .ok_or(MilestoneError::NotFound)?;
        let _ = notify_milestone_reached(conn, actor, &model).await;
    }
    Ok(())
}

/// 里程碑达成 ⇒ 通知负责人（projecty-agent/docs/23 §7.8）。
/// 接收人 = `owner_user_id`；为空时退回**项目负责人**（与前端显示口径一致）。
async fn notify_milestone_reached<C: ConnectionTrait + Send + Sync>(conn: &C, actor: &CurrentUser, milestone: &milestones::Model) -> Result<(), MilestoneError> {
    let recipients = match milestone.owner_user_id {
        Some(owner) => vec![owner],
        None => notification_service::project_manager_ids(conn, milestone.project_id).await?,
    };
    if recipients.is_empty() {
        return Ok(());
    }
    let project = projects::Entity::find_by_id(milestone.project_id).one(conn).await?.ok_or(MilestoneError::NotFound)?;
    let actor_name = notification_service::display_name_of(conn, actor.user_id).await?;
    let summary = format!("里程碑「{}」已达成：全部关联任务完成", milestone.name);
    notification_service::notify_project_event(
        conn,
        &recipients,
        actor.user_id,
        &actor_name,
        &project.project_key,
        notification_service::KIND_MILESTONE_REACHED,
        summary,
    )
    .await?;
    Ok(())
}

