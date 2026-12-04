//! 工时记录：登记、修改、逻辑删除、列表查询。
//! 登记人默认为当前用户；超管可编辑任意记录；其他人仅能编辑自己的。
//! 变更均与 operation_logs 在同一事务内提交。
use chrono::{DateTime, NaiveDate, Utc};
use projecty_entity::{projects, tasks, users, work_logs};
use rust_decimal::Decimal;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::application::authz;
use crate::http::extractors::CurrentUser;

#[derive(Debug, thiserror::Error)]
pub enum WorkLogError {
    #[error("工时记录不存在")]
    NotFound,
    #[error("没有当前项目的操作权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

#[derive(Debug, Deserialize)]
pub struct CreateWorkLogRequest {
    pub project_id: Option<Uuid>,
    pub project_key: Option<String>,
    pub task_id: Option<Uuid>,
    pub task_key: Option<String>,
    pub work_date: NaiveDate,
    pub hours: Decimal,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WorkLogView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_key: Option<String>,
    pub task_id: Option<Uuid>,
    pub task_key: Option<String>,
    pub user_id: Uuid,
    pub user_name: String,
    pub work_date: NaiveDate,
    pub hours: Decimal,
    /// `manual` = 人报的，`auto` = 完成任务时按预估补的。
    pub source: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub project_id: Option<Uuid>,
    pub project_key: Option<String>,
    pub task_id: Option<Uuid>,
    pub task_key: Option<String>,
    pub user_id: Option<Uuid>,
    pub date_from: Option<NaiveDate>,
    pub date_to: Option<NaiveDate>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

/// 工时分页响应：`items` 按日期**倒序**（最新在前），`has_more` = 还有更早的记录。
/// `total_hours` = 当前筛选条件下的**全部**工时合计（不随分页截断，供前端/MCP 直接做汇总）。
#[derive(Debug, Serialize)]
pub struct WorkLogListResponse {
    pub items: Vec<WorkLogView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
    pub total_hours: Option<Decimal>,
}

fn normalized_page(q: &ListQuery) -> (u64, u64) {
    (q.page.unwrap_or(1).max(1), q.page_size.unwrap_or(30).clamp(1, 100))
}

/// 应用分页到工时查询:返回 (当前页 rows, has_more, total, total_hours)。
async fn paginate_work_logs(db: &DatabaseConnection, stmt: sea_orm::Select<work_logs::Entity>, page: u64, page_size: u64) -> Result<(Vec<work_logs::Model>, bool, u64, Option<Decimal>), WorkLogError> {
    let total = stmt.clone().count(db).await?;
    // 筛选条件下**全部**工时的合计 —— 不随分页截断, 前端/MCP 用它做汇总(别拿当前页累加)。
    let total_hours: Option<Decimal> = stmt
        .clone()
        .select_only()
        .column_as(work_logs::Column::Hours.sum(), "total_hours")
        .into_model::<TotalHoursRow>()
        .one(db)
        .await?
        .and_then(|row| row.total_hours);
    let rows = stmt.order_by_desc(work_logs::Column::WorkDate).offset((page - 1) * page_size).limit(page_size + 1).all(db).await?;
    let has_more = rows.len() > page_size as usize;
    let rows = rows.into_iter().take(page_size as usize).collect::<Vec<_>>();
    Ok((rows, has_more, total, total_hours))
}

#[derive(Debug, FromQueryResult)]
struct TotalHoursRow {
    total_hours: Option<Decimal>,
}

/// 从请求中解析 (project_id, task_id)。
/// 优先级：task_key > task_id > project_key > project_id。
/// task_key 能同时推断 project_id 和 task_id。
async fn resolve_project_and_task(db: &DatabaseConnection, req: &CreateWorkLogRequest) -> Result<(Uuid, Option<Uuid>), WorkLogError> {
    // 1) task_key → 查任务，拿到 project_id + task_id
    if let Some(ref tk) = req.task_key {
        let task = tasks::Entity::find()
            .filter(tasks::Column::TaskKey.eq(tk.as_str()))
            .filter(tasks::Column::DeletedAt.is_null())
            .one(db)
            .await?
            .ok_or(WorkLogError::NotFound)?;
        return Ok((task.project_id, Some(task.id)));
    }

    // 2) task_id → 查任务拿 project_id
    if let Some(tid) = req.task_id {
        let task = tasks::Entity::find_by_id(tid).filter(tasks::Column::DeletedAt.is_null()).one(db).await?.ok_or(WorkLogError::NotFound)?;
        return Ok((task.project_id, Some(tid)));
    }

    // 3) project_key → 查项目拿 project_id
    if let Some(ref pk) = req.project_key {
        let project = projects::Entity::find()
            .filter(projects::Column::ProjectKey.eq(pk.as_str()))
            .filter(projects::Column::DeletedAt.is_null())
            .one(db)
            .await?
            .ok_or(WorkLogError::NotFound)?;
        return Ok((project.id, None));
    }

    // 4) project_id 直接给
    if let Some(pid) = req.project_id {
        return Ok((pid, None));
    }

    Err(WorkLogError::InvalidInput("必须提供 task_key / task_id / project_key / project_id 之一".to_owned()))
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, request: CreateWorkLogRequest) -> Result<WorkLogView, WorkLogError> {
    // 解析 project：优先从 task_key/task_id 推断，然后用 project_id/project_key
    let (project_id, resolved_task_id) = resolve_project_and_task(db, &request).await?;
    let project = projects::Entity::find_by_id(project_id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WorkLogError::NotFound)?;

    if !authz::can_access_project(db, current_user.system_role, current_user.user_id, project.id).await? {
        return Err(WorkLogError::Forbidden);
    }

    if let Some(tid) = resolved_task_id {
        let task = tasks::Entity::find_by_id(tid).filter(tasks::Column::DeletedAt.is_null()).one(db).await?.ok_or(WorkLogError::NotFound)?;
        if task.project_id != project.id {
            return Err(WorkLogError::InvalidInput("task 不属于指定 project".to_owned()));
        }
    }
    validate_hours(request.hours)?;
    let description = request.description.map(|d| d.trim().to_owned()).filter(|d| !d.is_empty());
    if let Some(ref desc) = description
        && desc.chars().count() > 500
    {
        return Err(WorkLogError::InvalidInput("description 不能超过 500 字符".to_owned()));
    }
    let now = Utc::now();
    let user = users::Entity::find_by_id(current_user.user_id).one(db).await?.ok_or(WorkLogError::NotFound)?;

    let txn = db.begin().await?;
    let work_log = work_logs::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(project.id),
        task_id: Set(resolved_task_id),
        user_id: Set(current_user.user_id),
        work_date: Set(request.work_date),
        hours: Set(request.hours),
        source: Set(work_logs::SOURCE_MANUAL.to_owned()),
        description: Set(description.clone()),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&txn)
    .await?;

    crate::modules::audit::writer::insert(
        &txn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "work_log",
            action: "work_log_created".to_owned(),
            project_id: Some(project.id),
            task_id: request.task_id,
            target_type: "work_log".to_owned(),
            target_id: Some(work_log.id),
            summary: format!("登记工时 {}h ({})", request.hours, request.work_date),
            diff: Some(json!({"work_date": request.work_date, "hours": request.hours, "task_id": request.task_id, "description": description})),
            snapshot: None,
            output_snapshot: serde_json::to_value(&work_log).ok(),
            result: None,
        },
    )
    .await?;

    txn.commit().await?;
    Ok(build_view(&work_log, &user, Some(&project.project_key), None))
}

/// 决定流水按谁过滤（2026-11-22 修「项目汇总 91.9h / 流水 79.4h」口径不一致）：
/// - 显式 `user_id` → 按指定人（原语义，超管查他人）
/// - 无 `user_id` 但带 `project_id`/`task_id` 范围 → `None` = 不过滤用户，返回该范围全员，
///   与 `stats::sum_hours_range(Uuid::nil(), project_id)` 的项目汇总同源
/// - 纯无参 → 仍按本人，保住 MCP「不传参数默认返回我自己的」契约
///
/// 抽成纯函数便于单测三种语义，不必起真库。注意入参是**已解析**过的 query
/// （`project_key`/`task_key` 已在 `list()` 里换成 `project_id`/`task_id`）。
fn filter_user_for(query: &ListQuery, current_user_id: Uuid) -> Option<Uuid> {
    match query.user_id {
        Some(uid) => Some(uid),
        None if query.project_id.is_some() || query.task_id.is_some() => None,
        None => Some(current_user_id),
    }
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, mut query: ListQuery) -> Result<WorkLogListResponse, WorkLogError> {
    // project_key → project_id
    if let Some(ref pk) = query.project_key {
        let project = projects::Entity::find()
            .filter(projects::Column::ProjectKey.eq(pk.as_str()))
            .filter(projects::Column::DeletedAt.is_null())
            .one(db)
            .await?
            .ok_or(WorkLogError::NotFound)?;
        query.project_id = Some(project.id);
    }
    // task_key → task_id。顺带记下任务所属项目：范围全员查询要用它做访问权限检查
    // （原先只按 user 过滤，用不到项目，所以没解析这一步）。
    let mut scope_project_id = query.project_id;
    if let Some(ref tk) = query.task_key {
        let task = tasks::Entity::find()
            .filter(tasks::Column::TaskKey.eq(tk.as_str()))
            .filter(tasks::Column::DeletedAt.is_null())
            .one(db)
            .await?
            .ok_or(WorkLogError::NotFound)?;
        query.task_id = Some(task.id);
        if scope_project_id.is_none() {
            scope_project_id = Some(task.project_id);
        }
    }

    let mut stmt = work_logs::Entity::find().filter(work_logs::Column::DeletedAt.is_null());

    let is_admin = current_user.system_role.is_super_admin();
    let filter_by_user = filter_user_for(&query, current_user.user_id);

    // 只传了 task_id（没传 task_key / project_id）且要走范围全员时，才反查它所属项目
    // 供鉴权用；显式指定了 user_id 时不需要，省一次 DB。
    if filter_by_user.is_none() && scope_project_id.is_none() {
        if let Some(tid) = query.task_id {
            let task = tasks::Entity::find_by_id(tid)
                .filter(tasks::Column::DeletedAt.is_null())
                .one(db)
                .await?
                .ok_or(WorkLogError::NotFound)?;
            scope_project_id = Some(task.project_id);
        }
    }

    match filter_by_user {
        Some(u) if u == current_user.user_id => {
            // 查自己：放行
        }
        Some(_) => {
            // 查指定他人：沿用原鉴权
            if let Some(pid) = query.project_id {
                if !authz::can_access_project(db, current_user.system_role, current_user.user_id, pid).await? {
                    return Err(WorkLogError::Forbidden);
                }
            } else if !is_admin {
                return Err(WorkLogError::Forbidden);
            }
        }
        None => {
            // 范围全员：与 list_by_project / list_by_task 同口径，必须能访问该项目
            let pid = scope_project_id.ok_or(WorkLogError::Forbidden)?;
            if !authz::can_access_project(db, current_user.system_role, current_user.user_id, pid).await? {
                return Err(WorkLogError::Forbidden);
            }
        }
    }
    if let Some(uid) = filter_by_user {
        stmt = stmt.filter(work_logs::Column::UserId.eq(uid));
    }

    if let Some(pid) = query.project_id {
        stmt = stmt.filter(work_logs::Column::ProjectId.eq(pid));
    }
    if let Some(tid) = query.task_id {
        stmt = stmt.filter(work_logs::Column::TaskId.eq(tid));
    }
    if let Some(from) = query.date_from {
        stmt = stmt.filter(work_logs::Column::WorkDate.gte(from));
    }
    if let Some(to) = query.date_to {
        stmt = stmt.filter(work_logs::Column::WorkDate.lte(to));
    }

    let (page, page_size) = normalized_page(&query);
    let (rows, has_more, total, total_hours) = paginate_work_logs(db, stmt, page, page_size).await?;
    let items = views_with_enrichment(db, rows).await?;
    Ok(WorkLogListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
        total_hours,
    })
}

pub async fn list_by_project(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, query: ListQuery) -> Result<WorkLogListResponse, WorkLogError> {
    let project = projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WorkLogError::NotFound)?;
    if !authz::can_access_project(db, current_user.system_role, current_user.user_id, project.id).await? {
        return Err(WorkLogError::Forbidden);
    }
    let mut stmt = work_logs::Entity::find()
        .filter(work_logs::Column::DeletedAt.is_null())
        .filter(work_logs::Column::ProjectId.eq(project.id));

    if let Some(uid) = query.user_id {
        stmt = stmt.filter(work_logs::Column::UserId.eq(uid));
    }
    if let Some(tid) = query.task_id {
        stmt = stmt.filter(work_logs::Column::TaskId.eq(tid));
    }
    if let Some(from) = query.date_from {
        stmt = stmt.filter(work_logs::Column::WorkDate.gte(from));
    }
    if let Some(to) = query.date_to {
        stmt = stmt.filter(work_logs::Column::WorkDate.lte(to));
    }

    let (page, page_size) = normalized_page(&query);
    let (rows, has_more, total, total_hours) = paginate_work_logs(db, stmt, page, page_size).await?;
    let mut views = views_with_enrichment(db, rows).await?;
    for v in &mut views {
        v.project_key = Some(project.project_key.clone());
    }
    Ok(WorkLogListResponse {
        items: views,
        page,
        page_size,
        has_more,
        total,
        total_hours,
    })
}

pub async fn list_by_task(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, page: u64, page_size: u64) -> Result<WorkLogListResponse, WorkLogError> {
    let task = tasks::Entity::find()
        .filter(tasks::Column::TaskKey.eq(task_key))
        .filter(tasks::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WorkLogError::NotFound)?;
    let project = projects::Entity::find_by_id(task.project_id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WorkLogError::NotFound)?;
    if !authz::can_access_project(db, current_user.system_role, current_user.user_id, project.id).await? {
        return Err(WorkLogError::Forbidden);
    }
    let stmt = work_logs::Entity::find().filter(work_logs::Column::DeletedAt.is_null()).filter(work_logs::Column::TaskId.eq(task.id));
    let page = page.max(1);
    let page_size = page_size.clamp(1, 100);
    let (rows, has_more, total, total_hours) = paginate_work_logs(db, stmt, page, page_size).await?;
    let mut views = views_with_enrichment(db, rows).await?;
    for v in &mut views {
        v.project_key = Some(project.project_key.clone());
        v.task_key = Some(task.task_key.clone());
    }
    Ok(WorkLogListResponse {
        items: views,
        page,
        page_size,
        has_more,
        total,
        total_hours,
    })
}

// ---- helpers ----

fn validate_hours(hours: Decimal) -> Result<(), WorkLogError> {
    if hours <= Decimal::ZERO {
        Err(WorkLogError::InvalidInput("hours 必须大于 0".to_owned()))
    } else if hours > Decimal::from(24) {
        Err(WorkLogError::InvalidInput("hours 不能超过 24".to_owned()))
    } else {
        Ok(())
    }
}

fn build_view(wl: &work_logs::Model, user: &users::Model, project_key: Option<&str>, task_key: Option<&str>) -> WorkLogView {
    WorkLogView {
        id: wl.id,
        project_id: wl.project_id,
        project_key: project_key.map(|s| s.to_owned()),
        task_id: wl.task_id,
        task_key: task_key.map(|s| s.to_owned()),
        user_id: wl.user_id,
        user_name: user.display_name.clone(),
        work_date: wl.work_date,
        hours: wl.hours,
        source: wl.source.clone(),
        description: wl.description.clone(),
        created_at: wl.created_at,
        updated_at: wl.updated_at,
    }
}

async fn views_with_enrichment(db: &DatabaseConnection, rows: Vec<work_logs::Model>) -> Result<Vec<WorkLogView>, WorkLogError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    use std::collections::HashMap;
    let user_ids: Vec<Uuid> = rows.iter().map(|r| r.user_id).collect();
    let users_map: HashMap<Uuid, users::Model> = users::Entity::find()
        .filter(users::Column::Id.is_in(user_ids))
        .filter(users::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|u| (u.id, u))
        .collect();

    let project_ids: Vec<Uuid> = rows.iter().map(|r| r.project_id).collect();
    let projects_map: HashMap<Uuid, projects::Model> = projects::Entity::find()
        .filter(projects::Column::Id.is_in(project_ids))
        .filter(projects::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();

    let task_ids: Vec<Uuid> = rows.iter().filter_map(|r| r.task_id).collect();
    let tasks_map: HashMap<Uuid, tasks::Model> = if task_ids.is_empty() {
        HashMap::new()
    } else {
        tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(task_ids))
            .filter(tasks::Column::DeletedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|t| (t.id, t))
            .collect()
    };

    let mut views = Vec::with_capacity(rows.len());
    for wl in rows {
        let user = users_map.get(&wl.user_id).ok_or(WorkLogError::NotFound)?;
        let pk = projects_map.get(&wl.project_id).map(|p| p.project_key.clone());
        let tk = wl.task_id.and_then(|tid| tasks_map.get(&tid).map(|t| t.task_key.clone()));
        views.push(WorkLogView {
            id: wl.id,
            project_id: wl.project_id,
            project_key: pk,
            task_id: wl.task_id,
            task_key: tk,
            user_id: wl.user_id,
            user_name: user.display_name.clone(),
            work_date: wl.work_date,
            hours: wl.hours,
            source: wl.source,
            description: wl.description,
            created_at: wl.created_at,
            updated_at: wl.updated_at,
        });
    }
    Ok(views)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(user: Option<Uuid>, project: Option<Uuid>, task: Option<Uuid>) -> ListQuery {
        ListQuery {
            project_id: project,
            project_key: None,
            task_id: task,
            task_key: None,
            user_id: user,
            date_from: None,
            date_to: None,
            page: None,
            page_size: None,
        }
    }

    #[test]
    fn no_params_defaults_to_current_user() {
        let me = Uuid::new_v4();
        assert_eq!(filter_user_for(&q(None, None, None), me), Some(me));
    }

    #[test]
    fn project_scope_without_user_returns_all_members() {
        let me = Uuid::new_v4();
        let project = Uuid::new_v4();
        // 项目维度、无 user_id → 范围全员（与项目汇总同源）
        assert_eq!(filter_user_for(&q(None, Some(project), None), me), None);
    }

    #[test]
    fn task_scope_without_user_returns_all_members() {
        let me = Uuid::new_v4();
        let task = Uuid::new_v4();
        assert_eq!(filter_user_for(&q(None, None, Some(task)), me), None);
    }

    #[test]
    fn explicit_user_wins_over_scope() {
        let me = Uuid::new_v4();
        let other = Uuid::new_v4();
        let project = Uuid::new_v4();
        // 显式指定人（含超管查他人）优先，范围不再放开成全员
        assert_eq!(filter_user_for(&q(Some(other), Some(project), None), me), Some(other));
    }

    #[test]
    fn explicit_self_under_scope_stays_self() {
        let me = Uuid::new_v4();
        let project = Uuid::new_v4();
        // 显式传自己 → 仍是本人，不能用「带范围」覆盖掉
        assert_eq!(filter_user_for(&q(Some(me), Some(project), None), me), Some(me));
    }
}
