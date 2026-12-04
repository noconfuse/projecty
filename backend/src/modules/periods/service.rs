//! 项目周期（period）的应用服务。
use chrono::{DateTime, NaiveDate, Utc};
use projecty_entity::{periods, projects, task_periods, tasks};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, QueryOrder, Set, Statement, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use crate::{
    application::authz,
    http::extractors::CurrentUser,
    modules::notifications::service as notification_service,
    modules::tasks::service::{defer_one, user_can_read_project},
};

#[derive(Debug, thiserror::Error)]
pub enum PeriodError {
    #[error("周期不存在")]
    NotFound,
    #[error("没有项目管理权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("数据序列化错误：{0}")]
    Serialization(#[from] serde_json::Error),
}

#[derive(Debug, Serialize)]
pub struct PeriodView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub status: String,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    pub task_total: i64,
    pub task_done: i64,
    /// 任务完成百分比 0-100
    pub progress_percent: i32,
    /// 时间流逝百分比 0-100 (基于 start_date ~ end_date)
    pub time_percent: i32,
    /// 健康度: closed(已关闭) / on_track(正常) / at_risk(有风险) / off_track(落后) / none(无日期)
    pub health: String,
    /// 距结束日期剩余天数; 已过期为负数; 无 end_date 为 None
    pub days_remaining: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}
#[derive(Debug, Serialize)]
pub struct PeriodListResponse {
    pub items: Vec<PeriodView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}
/// 项目视图附带的当前周期摘要(项目列表/概览用)。
#[derive(Debug, Serialize, Clone)]
pub struct PeriodBrief {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    pub task_total: i64,
    pub task_done: i64,
}
#[derive(Debug, Deserialize)]
pub struct CreatePeriodRequest {
    pub name: String,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
}
#[derive(Debug, Deserialize)]
pub struct UpdatePeriodRequest {
    pub name: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
}
#[derive(Debug, Deserialize)]
pub struct DeletePeriodRequest {
    pub reason: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct DeferTasksResponse {
    pub deferred: usize,
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, page: u64, page_size: u64) -> Result<PeriodListResponse, PeriodError> {
    let project = find_project(db, project_key).await?;
    if !user_can_read_project(db, current_user, project.id).await? {
        return Err(PeriodError::Forbidden);
    }
    let models = periods::Entity::find()
        .filter(periods::Column::ProjectId.eq(project.id))
        .filter(periods::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let stats = period_task_stats(db, project.id).await?;
    let status_rank = |status: &str| match status {
        "active" => 0,
        "planned" => 1,
        _ => 2,
    };
    let mut items: Vec<PeriodView> = models
        .into_iter()
        .map(|model| {
            let (task_total, task_done) = stats.get(&model.id).cloned().unwrap_or((0, 0));
            PeriodView::from_with_stats(model, task_total, task_done)
        })
        .collect();
    items.sort_by(|a, b| {
        status_rank(&a.status)
            .cmp(&status_rank(&b.status))
            // 无开始日期的排在同组最后
            .then_with(|| a.start_date.map(Reverse).cmp(&b.start_date.map(Reverse)))
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    let total = items.len() as u64;
    let page = page.max(1);
    let page_size = page_size.clamp(1, 100);
    let start = ((page - 1) * page_size) as usize;
    let has_more = start + (page_size as usize) < items.len();
    let items = items.into_iter().skip(start).take(page_size as usize).collect();
    Ok(PeriodListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 周期关联任务统计：未删除任务按周期聚合，done 类状态计完成。
/// 一条聚合 SQL，未关联任务的周期补 0。
async fn period_task_stats(db: &DatabaseConnection, project_id: Uuid) -> Result<HashMap<Uuid, (i64, i64)>, PeriodError> {
    #[derive(Debug, FromQueryResult)]
    struct PeriodStat {
        period_id: Uuid,
        total: i64,
        done: i64,
    }
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT tp.period_id AS period_id, COUNT(*) AS total, COUNT(*) FILTER (WHERE ps.category = 'done') AS done FROM tasks t JOIN task_periods tp ON tp.task_id = t.id JOIN project_statuses ps ON ps.id = t.status_id WHERE t.project_id = $1 AND t.deleted_at IS NULL GROUP BY tp.period_id",
        [project_id.into()],
    );
    Ok(PeriodStat::find_by_statement(statement)
        .all(db)
        .await?
        .into_iter()
        .map(|row| (row.period_id, (row.total, row.done)))
        .collect())
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: CreatePeriodRequest) -> Result<PeriodView, PeriodError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let name = required_name(request.name)?;
    validate_dates(request.start_date, request.end_date)?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let model = periods::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(project.id),
        name: Set(name.clone()),
        status: Set("planned".to_owned()),
        start_date: Set(request.start_date),
        end_date: Set(request.end_date),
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
        "period_created",
        format!("创建周期：{name}"),
        json!({"name": name, "start_date": request.start_date, "end_date": request.end_date}),
        serde_json::to_value(&model).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(PeriodView::from_with_stats(model, 0, 0))
}

pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, request: UpdatePeriodRequest) -> Result<PeriodView, PeriodError> {
    let model = periods::Entity::find_by_id(id)
        .filter(periods::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(PeriodError::NotFound)?;
    require_manager(db, current_user, model.project_id).await?;
    if model.status == "closed" {
        return Err(PeriodError::InvalidInput("周期已关闭，不可修改名称或日期".to_owned()));
    }
    // 新值缺省取旧值，用合并后的最终值校验区间
    validate_dates(request.start_date.or(model.start_date), request.end_date.or(model.end_date))?;
    let mut active: periods::ActiveModel = model.clone().into();
    let mut changes = serde_json::Map::new();
    if let Some(name) = request.name {
        let value = required_name(name)?;
        active.name = Set(value.clone());
        changes.insert("name".to_owned(), json!(value));
    }
    if let Some(start_date) = request.start_date {
        active.start_date = Set(Some(start_date));
        changes.insert("start_date".to_owned(), json!(start_date));
    }
    if let Some(end_date) = request.end_date {
        active.end_date = Set(Some(end_date));
        changes.insert("end_date".to_owned(), json!(end_date));
    }
    if changes.is_empty() {
        return Ok(PeriodView::from_with_stats(model, 0, 0));
    }
    active.updated_at = Set(Utc::now());
    let txn = db.begin().await?;
    let updated = active.update(&txn).await?;
    write_log(
        &txn,
        current_user,
        Some(model.project_id),
        None,
        "period_updated",
        format!("更新周期：{}", model.name),
        json!(changes),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(PeriodView::from_with_stats(updated, 0, 0))
}

/// 开启周期。应用层预检给出友好提示，uq_periods_project_active 部分唯一索引兜底并发。
pub async fn start(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<PeriodView, PeriodError> {
    let model = periods::Entity::find_by_id(id)
        .filter(periods::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(PeriodError::NotFound)?;
    require_manager(db, current_user, model.project_id).await?;
    match model.status.as_str() {
        "active" => return Err(PeriodError::InvalidInput("周期已处于开启状态".to_owned())),
        "closed" => return Err(PeriodError::InvalidInput("周期已关闭，无法开启".to_owned())),
        _ => {}
    }
    let active_count = periods::Entity::find()
        .filter(periods::Column::ProjectId.eq(model.project_id))
        .filter(periods::Column::Status.eq("active"))
        .filter(periods::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    if active_count > 0 {
        return Err(PeriodError::InvalidInput("项目已有开启中的周期，请先关闭后再开启新周期".to_owned()));
    }
    let mut active: periods::ActiveModel = model.clone().into();
    active.status = Set("active".to_owned());
    active.updated_at = Set(Utc::now());
    let txn = db.begin().await?;
    let updated = active.update(&txn).await.map_err(map_unique_active_violation)?;
    write_log(
        &txn,
        current_user,
        Some(model.project_id),
        None,
        "period_started",
        format!("开启周期：{}", model.name),
        json!({"period_id": model.id, "name": model.name}),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    txn.commit().await?;
    // 周期开启 ⇒ 通知本周期内任务的负责人「该开工了」（projecty-agent/docs/23 §7.8）。
    // ⚠️ 放在 commit **之后**：通知失败不该把「周期已开启」这件事回滚掉。
    let _ = notify_period_started(db, current_user, &model).await;
    Ok(PeriodView::from_with_stats(updated, 0, 0))
}

/// 关闭周期。前置：周期内所有未删除任务均为 done 类状态。
pub async fn close(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<PeriodView, PeriodError> {
    let model = periods::Entity::find_by_id(id)
        .filter(periods::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(PeriodError::NotFound)?;
    require_manager(db, current_user, model.project_id).await?;
    match model.status.as_str() {
        "active" => {}
        "closed" => return Err(PeriodError::InvalidInput("周期已关闭".to_owned())),
        _ => return Err(PeriodError::InvalidInput("仅开启中的周期能关闭".to_owned())),
    }
    let pending = pending_task_count(db, model.id).await?;
    if pending > 0 {
        return Err(PeriodError::InvalidInput(format!(
            "周期「{}」还有 {} 个未完成任务，完成或顺延到下一周期后才能关闭",
            model.name, pending
        )));
    }
    let mut active: periods::ActiveModel = model.clone().into();
    active.status = Set("closed".to_owned());
    active.updated_at = Set(Utc::now());
    let txn = db.begin().await?;
    let updated = active.update(&txn).await?;
    write_log(
        &txn,
        current_user,
        Some(model.project_id),
        None,
        "period_closed",
        format!("关闭周期：{}", model.name),
        json!({"period_id": model.id, "name": model.name}),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    txn.commit().await?;
    // 周期关闭 ⇒ 通知项目负责人「本周期收口了，可以开下一个」（projecty-agent/docs/23 §7.8）
    let _ = notify_period_closed(db, current_user, &model).await;
    Ok(PeriodView::from_with_stats(updated, 0, 0))
}

/// 把周期内所有阻塞关闭的任务(及其全部子任务)批量顺延到最早的未开启周期。
/// 与 close 共用同一候选筛选,批量顺延后周期即可关闭。
pub async fn defer_tasks(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<DeferTasksResponse, PeriodError> {
    let model = periods::Entity::find_by_id(id)
        .filter(periods::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(PeriodError::NotFound)?;
    require_manager(db, current_user, model.project_id).await?;
    if model.status != "active" {
        return Err(PeriodError::InvalidInput("仅开启中的周期能批量顺延".to_owned()));
    }
    let target = earliest_planned_period(db, model.project_id, None)
        .await?
        .ok_or(PeriodError::InvalidInput("请先创建下一个周期".to_owned()))?;
    #[derive(Debug, FromQueryResult)]
    struct PendingTask {
        id: Uuid,
    }
    let statement = Statement::from_sql_and_values(DatabaseBackend::Postgres, format!("SELECT DISTINCT t.id AS id {PENDING_TASKS_FROM}"), [id.into()]);
    // 候选任务 + 其未删除子任务(无条件跟随,含已完成),去重后逐个顺延。
    let mut task_ids: HashSet<Uuid> = PendingTask::find_by_statement(statement).all(db).await?.into_iter().map(|row| row.id).collect();
    if !task_ids.is_empty() {
        let children = tasks::Entity::find()
            .filter(tasks::Column::ParentTaskId.is_in(task_ids.iter().cloned().collect::<Vec<_>>()))
            .filter(tasks::Column::DeletedAt.is_null())
            .all(db)
            .await?;
        for child in children {
            task_ids.insert(child.id);
        }
    }
    let deferred = task_ids.len();
    if deferred > 0 {
        let now = Utc::now();
        let txn = db.begin().await?;
        for task_id in &task_ids {
            defer_one(&txn, *task_id, model.id, target.id, now).await.map_err(map_task_defer_error)?;
        }
        write_log(
            &txn,
            current_user,
            Some(model.project_id),
            None,
            "period_deferred",
            format!("批量顺延周期「{}」{} 个任务到「{}」", model.name, deferred, target.name),
            json!({"period_id": model.id, "target_period_id": target.id, "deferred": deferred}),
            None,
        )
        .await?;
        txn.commit().await?;
    }
    Ok(DeferTasksResponse { deferred })
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, request: DeletePeriodRequest) -> Result<(), PeriodError> {
    let model = periods::Entity::find_by_id(id)
        .filter(periods::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(PeriodError::NotFound)?;
    require_manager(db, current_user, model.project_id).await?;
    let now = Utc::now();
    let mut active: periods::ActiveModel = model.clone().into();
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.delete_reason = Set(request.reason.clone());
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    // 无外键约束，关联行必须手工清理
    task_periods::Entity::delete_many().filter(task_periods::Column::PeriodId.eq(model.id)).exec(&txn).await?;
    active.update(&txn).await?;
    write_log(
        &txn,
        current_user,
        Some(model.project_id),
        None,
        "period_deleted",
        format!("删除周期：{}", model.name),
        json!({"reason": request.reason, "deleted_at": now}),
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

/// 关闭阻塞与批量顺延共用的候选任务筛选:
/// 周期内未完成、未顺延出本周期、且没有其他未关闭周期关联(跨周期豁免)的任务。
const PENDING_TASKS_FROM: &str = "FROM tasks t JOIN task_periods tp ON tp.task_id = t.id JOIN project_statuses ps ON ps.id = t.status_id WHERE tp.period_id = $1 AND t.deleted_at IS NULL AND ps.category <> 'done' AND tp.deferred_at IS NULL AND NOT EXISTS (SELECT 1 FROM task_periods tp2 JOIN periods p2 ON p2.id = tp2.period_id WHERE tp2.task_id = t.id AND tp2.period_id <> $1 AND p2.status <> 'closed' AND p2.deleted_at IS NULL)";

/// 关闭前置:仍阻塞周期关闭的任务数(未 done、未顺延、非跨周期)。
async fn pending_task_count(db: &DatabaseConnection, period_id: Uuid) -> Result<i64, PeriodError> {
    #[derive(Debug, FromQueryResult)]
    struct Progress {
        pending: i64,
    }
    let statement = Statement::from_sql_and_values(DatabaseBackend::Postgres, format!("SELECT COUNT(*) AS pending {PENDING_TASKS_FROM}"), [period_id.into()]);
    Ok(Progress::find_by_statement(statement).one(db).await?.map(|row| row.pending).unwrap_or(0))
}

/// 顺延写入只可能出数据库错误,其余按 400 透传文案。
fn map_task_defer_error(error: crate::modules::tasks::service::TaskError) -> PeriodError {
    match error {
        crate::modules::tasks::service::TaskError::Database(e) => PeriodError::Database(e),
        other => PeriodError::InvalidInput(other.to_string()),
    }
}

/// 项目最早的未开启周期,顺延的默认目标;可排除源周期(顺延不能落回源周期)。
pub async fn earliest_planned_period<C>(conn: &C, project_id: Uuid, exclude_period_id: Option<Uuid>) -> Result<Option<periods::Model>, PeriodError>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut query = periods::Entity::find()
        .filter(periods::Column::ProjectId.eq(project_id))
        .filter(periods::Column::DeletedAt.is_null())
        .filter(periods::Column::Status.eq("planned"))
        .order_by_asc(periods::Column::StartDate)
        .order_by_asc(periods::Column::CreatedAt);
    if let Some(exclude) = exclude_period_id {
        query = query.filter(periods::Column::Id.ne(exclude));
    }
    Ok(query.one(conn).await?)
}

/// 批量取项目的当前(开启中)周期摘要,项目列表/详情用;每项目至多一条(uq_periods_project_active)。
pub async fn current_period_briefs(db: &DatabaseConnection, project_ids: &[Uuid]) -> Result<HashMap<Uuid, PeriodBrief>, PeriodError> {
    if project_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let models = periods::Entity::find()
        .filter(periods::Column::ProjectId.is_in(project_ids.to_vec()))
        .filter(periods::Column::Status.eq("active"))
        .filter(periods::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let mut briefs = HashMap::new();
    for model in models {
        let stats = period_task_stats(db, model.project_id).await?;
        let (task_total, task_done) = stats.get(&model.id).cloned().unwrap_or((0, 0));
        briefs.insert(
            model.project_id,
            PeriodBrief {
                id: model.id,
                name: model.name,
                status: model.status,
                start_date: model.start_date,
                end_date: model.end_date,
                task_total,
                task_done,
            },
        );
    }
    Ok(briefs)
}

/// 并发开启两个周期撞 uq_periods_project_active 时映射回业务错误。
fn map_unique_active_violation(error: sea_orm::DbErr) -> PeriodError {
    let text = error.to_string();
    if text.contains("duplicate key") && text.contains("uq_periods_project_active") {
        PeriodError::InvalidInput("项目已有开启中的周期，请先关闭后再开启新周期".to_owned())
    } else {
        PeriodError::Database(error)
    }
}

async fn find_project(db: &DatabaseConnection, key: &str) -> Result<projects::Model, PeriodError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(PeriodError::NotFound)
}
/// 项目级管理闸门:判定统一走 `authz`,本模块只负责把错误映射成 `PeriodError`。
async fn require_manager(db: &DatabaseConnection, user: &CurrentUser, project_id: Uuid) -> Result<(), PeriodError> {
    let role = authz::effective_project_role(db, user.system_role, user.user_id, project_id).await?;
    authz::require_project_manager(role).map_err(|_| PeriodError::Forbidden)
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
) -> Result<(), PeriodError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "period",
            action: action.to_owned(),
            project_id,
            task_id,
            target_type: "period".to_owned(),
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
fn required_name(value: String) -> Result<String, PeriodError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(PeriodError::InvalidInput("周期名称不能为空".to_owned()));
    }
    if value.chars().count() > 160 {
        return Err(PeriodError::InvalidInput("周期名称不能超过 160 个字符".to_owned()));
    }
    Ok(value.to_owned())
}
fn validate_dates(start: Option<NaiveDate>, end: Option<NaiveDate>) -> Result<(), PeriodError> {
    if let (Some(start), Some(end)) = (start, end)
        && end < start
    {
        return Err(PeriodError::InvalidInput("结束日期不能早于开始日期".to_owned()));
    }
    Ok(())
}
impl PeriodView {
    fn from_with_stats(v: periods::Model, task_total: i64, task_done: i64) -> Self {
        let progress_percent = if task_total > 0 { ((task_done as f64 / task_total as f64) * 100.0) as i32 } else { 0 };
        let (time_percent, days_remaining, health) = compute_period_timing(&v, progress_percent);
        Self {
            id: v.id,
            project_id: v.project_id,
            name: v.name,
            status: v.status,
            start_date: v.start_date,
            end_date: v.end_date,
            task_total,
            task_done,
            progress_percent,
            time_percent,
            health,
            days_remaining,
            created_at: v.created_at,
            updated_at: v.updated_at,
            deleted_at: v.deleted_at,
        }
    }
}

/// 计算周期的时间流逝百分比、剩余天数和健康度。
fn compute_period_timing(v: &periods::Model, progress_percent: i32) -> (i32, Option<i32>, String) {
    // 已关闭的周期: 100% 时间, health=closed
    if v.status == "closed" {
        return (100, None, "closed".to_owned());
    }

    // 没有 end_date 就无法计算
    let Some(end) = v.end_date else {
        return (0, None, "none".to_owned());
    };

    let today = chrono::Utc::now().date_naive();
    let days_remaining = Some((end - today).num_days() as i32);

    // 没有 start_date 就用 end_date - 7 天估算
    let start = v.start_date.unwrap_or_else(|| end - chrono::Duration::days(7));
    let total_days = (end - start).num_days().max(1);
    let elapsed = (today - start).num_days().clamp(0, total_days);
    let time_percent = ((elapsed as f64 / total_days as f64) * 100.0) as i32;

    // 健康度: 时间已经走完了但进度还没到 → off_track
    //         进度 >= 时间 → on_track
    //         进度落后时间 < 20% → at_risk
    //         进度落后时间 >= 20% → off_track
    let health = if time_percent >= 100 && progress_percent < 100 {
        "off_track".to_owned()
    } else if progress_percent >= time_percent {
        "on_track".to_owned()
    } else if (time_percent - progress_percent) < 20 {
        "at_risk".to_owned()
    } else {
        "off_track".to_owned()
    };

    (time_percent, days_remaining, health)
}

/// 周期「建议关闭」检查: 所有关联任务(含父任务关联的子任务)全部完成时, 通知项目负责人可以关闭了。
/// 不自动改状态——「某一瞬间全完工」不等于「周期该结束」(冲刺中途干完活还会拉新任务进来),
/// 且 closed 不可逆(不能关联新任务/不能重开), 决策权留给人。由任务状态变更 hook 触发(仅 enters_done)。
/// 返回 true 表示本次变更触发了建议通知。
pub async fn suggest_close_for_period<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    period_id: Uuid,
    // 触发者（完成最后一个任务的人）——通知要排除他本人，且文案里要写是谁触发的。
    actor: &CurrentUser,
) -> Result<bool, PeriodError> {
    let model = periods::Entity::find_by_id(period_id)
        .filter(periods::Column::DeletedAt.is_null())
        .one(conn)
        .await?
        .ok_or(PeriodError::NotFound)?;

    if model.status == "closed" {
        return Ok(false);
    }

    // 还有未完成的关联任务吗? 直接走 period_task_stats_for_one 拿 total vs done
    let stats = period_task_stats_for_one(conn, period_id).await?;
    let (total, done) = stats.unwrap_or((0, 0));
    if total == 0 || total != done {
        return Ok(false);
    }

    // 全完工 ⇒ 建议项目负责人关闭（projecty-agent/docs/23 §7.8），不代做动作。
    let _ = notify_period_close_suggested(conn, actor, &model).await;
    Ok(true)
}

/// 单个周期的任务统计 (total, done), 泛型以接受 DatabaseTransaction。
async fn period_task_stats_for_one<C: ConnectionTrait>(conn: &C, period_id: Uuid) -> Result<Option<(i64, i64)>, PeriodError> {
    #[derive(Debug, FromQueryResult)]
    struct Stat {
        total: i64,
        done: i64,
    }
    let stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS total, COUNT(*) FILTER (WHERE ps.category = 'done') AS done FROM tasks t JOIN task_periods tp ON tp.task_id = t.id JOIN project_statuses ps ON ps.id = t.status_id WHERE tp.period_id = $1 AND t.deleted_at IS NULL",
        [period_id.into()],
    );
    Ok(Stat::find_by_statement(stmt).one(conn).await?.map(|s| (s.total, s.done)))
}

/// 周期开启 ⇒ 通知本周期内任务的负责人「该开工了」（projecty-agent/docs/23 §7.8）。
///
/// 接收人 = 周期内**未删除**任务的负责人（去重、排除触发者由 `notify_project_event` 兜）。
/// 没有任务 / 都没有负责人 ⇒ 没人可叫，直接返回。
async fn notify_period_started<C: ConnectionTrait + Send + Sync>(conn: &C, actor: &CurrentUser, period: &periods::Model) -> Result<(), PeriodError> {
    let task_ids: Vec<Uuid> = task_periods::Entity::find()
        .filter(task_periods::Column::PeriodId.eq(period.id))
        .all(conn)
        .await?
        .into_iter()
        .map(|row| row.task_id)
        .collect();
    if task_ids.is_empty() {
        return Ok(());
    }
    let linked = tasks::Entity::find()
        .filter(tasks::Column::Id.is_in(task_ids))
        .filter(tasks::Column::DeletedAt.is_null())
        .all(conn)
        .await?;
    let recipients: Vec<Uuid> = linked.iter().filter_map(|task| task.assignee_id).collect();
    if recipients.is_empty() {
        return Ok(());
    }
    let project = projects::Entity::find_by_id(period.project_id).one(conn).await?.ok_or(PeriodError::NotFound)?;
    let actor_name = notification_service::display_name_of(conn, actor.user_id).await?;
    let summary = format!("{actor_name} 开启了周期「{}」，本周期共 {} 个任务", period.name, linked.len());
    notification_service::notify_project_event(conn, &recipients, actor.user_id, &actor_name, &project.project_key, notification_service::KIND_PERIOD_STARTED, summary).await?;
    Ok(())
}

/// 周期关闭 ⇒ 通知**项目负责人**（projecty-agent/docs/23 §7.8）。
///
/// 为什么是负责人而不是任务负责人：关闭的前提是周期内任务**全部完成**，
/// 干活的人已经知道了；需要知道的是「可以开下一个周期了」的管理者。
async fn notify_period_closed<C: ConnectionTrait + Send + Sync>(conn: &C, actor: &CurrentUser, period: &periods::Model) -> Result<(), PeriodError> {
    let recipients = notification_service::project_manager_ids(conn, period.project_id).await?;
    if recipients.is_empty() {
        return Ok(());
    }
    let project = projects::Entity::find_by_id(period.project_id).one(conn).await?.ok_or(PeriodError::NotFound)?;
    let actor_name = notification_service::display_name_of(conn, actor.user_id).await?;
    let summary = format!("{actor_name} 关闭了周期「{}」，本周期任务已全部完成", period.name);
    notification_service::notify_project_event(conn, &recipients, actor.user_id, &actor_name, &project.project_key, notification_service::KIND_PERIOD_CLOSED, summary).await?;
    Ok(())
}

/// 周期任务全部完成 ⇒ 建议**项目负责人**关闭周期（projecty-agent/docs/23 §7.8）。
/// 接收人同 notify_period_closed：干活的人已经知道活完了，需要决策的是管理者。
async fn notify_period_close_suggested<C: ConnectionTrait + Send + Sync>(conn: &C, actor: &CurrentUser, period: &periods::Model) -> Result<(), PeriodError> {
    let recipients = notification_service::project_manager_ids(conn, period.project_id).await?;
    if recipients.is_empty() {
        return Ok(());
    }
    let project = projects::Entity::find_by_id(period.project_id).one(conn).await?.ok_or(PeriodError::NotFound)?;
    let actor_name = notification_service::display_name_of(conn, actor.user_id).await?;
    let summary = format!("{actor_name} 完成了周期「{}」的最后一个任务，本周期任务已全部完成，可以关闭了", period.name);
    notification_service::notify_project_event(
        conn,
        &recipients,
        actor.user_id,
        &actor_name,
        &project.project_key,
        notification_service::KIND_PERIOD_CLOSE_SUGGESTED,
        summary,
    )
    .await?;
    Ok(())
}

/// 一个任务关联的所有活跃周期 id: 用于 transition hook 批量触发「建议关闭」检查。
pub async fn active_periods_for_task<C: ConnectionTrait + Send + Sync>(conn: &C, task_id: Uuid) -> Result<Vec<Uuid>, PeriodError> {
    let links = task_periods::Entity::find()
        .filter(task_periods::Column::TaskId.eq(task_id))
        .filter(task_periods::Column::DeferredAt.is_null())
        .all(conn)
        .await?;
    let ids: HashSet<Uuid> = links.iter().map(|l| l.period_id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let periods: Vec<periods::Model> = periods::Entity::find()
        .filter(periods::Column::Id.is_in(ids))
        .filter(periods::Column::Status.ne("closed"))
        .filter(periods::Column::DeletedAt.is_null())
        .all(conn)
        .await?;
    Ok(periods.into_iter().map(|p| p.id).collect())
}
