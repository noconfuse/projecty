//! 风险告警扫描 worker（docs/16 §4.1，三期-b）。
//!
//! 异常检测是查询时实时计算（docs/14 §5 不物化），告警必须新增周期扫描：
//! 每 60s 拉近 30min 窗口——
//!   A 系列：anomalies::detect（超管 scope）过滤 high+
//!   H 系列：窗口内 success 日志逐条 risk::evaluate，过滤 high/critical
//! 每条命中经 alert_events 去重（PK 冲突即已报过），未报过则插 notifications
//! （risk_alert，接收人 = active 超管 ∪ 项目 manager）并入队 webhook alert.raised。
//! 扫描窗口 > 轮询间隔，重叠部分由 alert_events 去重兜底，不漏不重。

#[cfg(feature = "enterprise")]
use std::collections::{BTreeSet, HashMap};

use chrono::Utc;
#[cfg(feature = "enterprise")]
use chrono::Duration;
use projecty_entity::{milestones, projects};
use sea_orm::{ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QueryFilter, Statement, TransactionTrait};
use uuid::Uuid;

// A/H 系列风险告警的企业版依赖：社区版不编译这些导入。
#[cfg(feature = "enterprise")]
use projecty_entity::{operation_logs, project_members, tasks, users};
#[cfg(feature = "enterprise")]
use super::anomalies::{self, AnomalyScope};
#[cfg(feature = "enterprise")]
use super::risk::{self, RiskLevel};
#[cfg(feature = "enterprise")]
use super::service::build_risk_maps;

const POLL_INTERVAL_SECS: u64 = 60;
/// 扫描窗口（> 轮询间隔，重叠由 alert_events 去重兜底）——仅 A/H 告警段用。
#[cfg(feature = "enterprise")]
const SCAN_WINDOW: Duration = Duration::minutes(30);

pub async fn run(db: DatabaseConnection) {
    tracing::info!("alert scanner started, poll interval = {POLL_INTERVAL_SECS}s");
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(POLL_INTERVAL_SECS));
    loop {
        interval.tick().await;
        match scan_once(&db).await {
            Ok(n) if n > 0 => tracing::info!(notified = n, "alert scanner batch"),
            Err(e) => tracing::error!(?e, "alert scanner batch error"),
            _ => {}
        }
    }
}

/// 一轮扫描；返回本轮新告警条数。
///
/// 里程碑到期通知（日期驱动）社区版/企业版都跑；A/H 系列风险告警仅企业版编译。
pub(crate) async fn scan_once(db: &DatabaseConnection) -> Result<usize, sea_orm::DbErr> {
    let mut fired = 0;

    // 里程碑到期（**日期驱动**，与日志无关）：放在最前面，免得被下面「没有日志就早退」跳过。
    fired += scan_milestone_due(db).await?;

    #[cfg(feature = "enterprise")]
    {
    let since = Utc::now() - SCAN_WINDOW;
    // 「忽略该规则」白名单：A 系列在 detect 内过滤，H 系列在这里对每条 flag 兜底
    let ignores = super::rule_ignores::load_ignores(db).await?;

    // ---- A 系列：实时检测结果过滤 high+（§1 决策：critical + high 才告警，medium/low 仪表盘可见即可）----
    // 超管 scope：managed_project_ids=None 即全量
    let scope = AnomalyScope {
        actor_user_id: Uuid::nil(),
        managed_project_ids: None,
        project_id: None,
    };
    let high_anomalies = anomalies::detect(db, &scope, since).await?.into_iter().filter(|e| e.level >= RiskLevel::High);
    for event in high_anomalies {
        // dedup_key：{rule}:{task_id|target_id|api_key_id}:{window_end 至秒}——window_end 取事件内
        // 最后一跳日志时间，滑动窗口下稳定不变
        let anchor = event.task_id.or(event.target_id).or(event.api_key_id).map(|id| id.to_string()).unwrap_or_else(|| "none".to_owned());
        let dedup_key = format!("{}:{}:{}", event.rule, anchor, event.window_end.timestamp());
        if fire(
            db,
            dedup_key,
            event.rule,
            level_str(event.level),
            event.project_id,
            event.task_id,
            event.target_id,
            None,
            &event.sample_log_ids,
            &event.summary,
            event.task_key.as_deref(),
        )
        .await?
        {
            fired += 1;
        }
    }

    // ---- H 系列：窗口内日志逐条求值（evaluate 内置 success 前置，这里 SQL 层先过滤减量）----
    let rows = operation_logs::Entity::find()
        .filter(operation_logs::Column::CreatedAt.gte(since))
        .filter(operation_logs::Column::Result.eq("success"))
        .all(db)
        .await?;
    if rows.is_empty() {
        return Ok(fired);
    }
    let (status_categories, status_orders, member_roles, tasks_with_worklogs) = build_risk_maps(db, &rows).await?;
    let ctx = risk::RiskContext {
        status_categories: &status_categories,
        status_orders: &status_orders,
        member_roles: &member_roles,
        tasks_with_worklogs: &tasks_with_worklogs,
    };
    // task_key 批量预取（通知深链用）
    let task_ids: Vec<Uuid> = rows.iter().filter_map(|r| r.task_id).collect::<BTreeSet<_>>().into_iter().collect();
    let task_keys: HashMap<Uuid, String> = if task_ids.is_empty() {
        HashMap::new()
    } else {
        tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(task_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|t| (t.id, t.task_key))
            .collect()
    };

    for row in &rows {
        let ignored = |rule: &str| ignores.is_ignored(rule, row.project_id);
        for flag in risk::evaluate(row, &ctx).into_iter().filter(|f| f.level >= RiskLevel::High && !ignored(f.rule)) {
            // dedup_key：{rule}:{log_id}——每条日志最多告一次
            let dedup_key = format!("{}:{}", flag.rule, row.id);
            // 日志 summary 带上下文（哪个任务/项目），flag.reason 带风险定性，合并展示
            let summary = format!("{}：{}", row.summary, flag.reason);
            let task_key = row.task_id.and_then(|tid| task_keys.get(&tid)).map(String::as_str);
            if fire(
                db,
                dedup_key,
                flag.rule,
                level_str(flag.level),
                row.project_id,
                row.task_id,
                None,
                Some(row.id),
                &[row.id],
                &summary,
                task_key,
            )
            .await?
            {
                fired += 1;
            }
        }
    }
    } // end #[cfg(feature = "enterprise")] A/H 风险告警段
    Ok(fired)
}

/// 里程碑到期扫描（projecty-agent/docs/23 §7.8）：截止日已到 / 已过、仍未达成、未删除 ⇒ 通知负责人。
///
/// 与 A / H 系列**共用** `alert_events` 去重：`dedup_key = M1:{id}:{due_date}`
/// ⇒ 同一里程碑的同一截止日只报一次（改了截止日会再报一次，符合预期）。
///
/// ⚠️ 规则码只能 8 字符（`alert_events.rule` 是 `varchar(8)`），且沿用 A*/H* 的**短编号**约定
/// ⇒ 用 `M1`（M = 里程碑），不要写 `milestone_due`（那串是**通知 kind**，不是规则码）。
///
/// ⚠️ 这条是**日期驱动**、不是日志驱动，所以不经过 `risk::evaluate`，也**不走 `fire()`** ——
/// `fire()` 的接收人是「超管 ∪ 项目 manager」，而到期该找的是**里程碑负责人**。
async fn scan_milestone_due(db: &DatabaseConnection) -> Result<usize, sea_orm::DbErr> {
    let today = Utc::now().date_naive();
    let rows = milestones::Entity::find()
        .filter(milestones::Column::DeletedAt.is_null())
        .filter(milestones::Column::DueDate.lte(today))
        .all(db)
        .await?;
    // 达成不再读 `milestones.is_reached`（该列已废弃），改用与列表同一条统计口径。
    // 顺带跳过「没有关联任务」的里程碑：它只是还没挂任务，报「未达成」是误报。
    let stats = crate::modules::milestones::service::milestone_stats_map(db, None, None).await?;

    let mut fired = 0;
    for milestone in rows {
        let Some(due_date) = milestone.due_date else { continue };
        let (total, done) = stats.get(&milestone.id).copied().unwrap_or((0, 0));
        if total == 0 || crate::modules::milestones::service::is_reached_from_stats(total, done) {
            continue;
        }
        let dedup_key = format!("M1:{}:{}", milestone.id, due_date);
        let txn = db.begin().await?;
        let inserted = txn
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "INSERT INTO alert_events (dedup_key, rule, level, project_id, task_id, target_id, log_id, log_ids, notified_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8::jsonb, $9) ON CONFLICT (dedup_key) DO NOTHING",
                vec![
                    dedup_key.into(),
                    "M1".into(),
                    "high".into(),
                    Some(milestone.project_id).into(),
                    None::<Uuid>.into(),
                    Some(milestone.id).into(),
                    None::<Uuid>.into(),
                    serde_json::json!([]).into(),
                    Utc::now().into(),
                ],
            ))
            .await?;
        if inserted.rows_affected() == 0 {
            txn.rollback().await?;
            continue;
        }
        // 接收人 = 里程碑负责人；为空退回项目负责人（与前端显示口径一致）
        let recipients = match milestone.owner_user_id {
            Some(owner) => vec![owner],
            None => crate::modules::notifications::service::project_manager_ids(&txn, milestone.project_id).await?,
        };
        if let Some(project) = projects::Entity::find_by_id(milestone.project_id).one(&txn).await? {
            let summary = format!("里程碑「{}」已到期（截止 {}），仍未达成", milestone.name, due_date);
            crate::modules::notifications::service::notify_project_event(
                &txn,
                &recipients,
                Uuid::nil(),
                "系统巡检",
                &project.project_key,
                crate::modules::notifications::service::KIND_MILESTONE_DUE,
                summary,
            )
            .await?;
        }
        txn.commit().await?;
        fired += 1;
    }
    Ok(fired)
}

/// 去重 + 通知（§4.2/§4.3）：事务内先插 alert_events（ON CONFLICT DO NOTHING，
/// 0 行 = 已报过直接跳过），再展开接收人写 notifications + 入队 webhook。
/// 返回是否为本轮新告警。
#[cfg(feature = "enterprise")]
#[allow(clippy::too_many_arguments)]
async fn fire(
    db: &DatabaseConnection,
    dedup_key: String,
    rule: &str,
    level: &str,
    project_id: Option<Uuid>,
    task_id: Option<Uuid>,
    target_id: Option<Uuid>,
    log_id: Option<Uuid>,
    log_ids: &[Uuid],
    summary: &str,
    task_key: Option<&str>,
) -> Result<bool, sea_orm::DbErr> {
    let txn = db.begin().await?;
    // 关联日志样本（docs/18 §4）：A 系列存聚合事件的 sample_log_ids，H 系列冗余单条 log_id，
    // 前端「查看关联日志」按 id 集合精确跳转
    let log_ids_json = serde_json::json!(log_ids);
    let inserted = txn
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO alert_events (dedup_key, rule, level, project_id, task_id, target_id, log_id, log_ids, notified_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8::jsonb, $9) ON CONFLICT (dedup_key) DO NOTHING",
            vec![dedup_key.into(), rule.into(), level.into(), project_id.into(), task_id.into(), target_id.into(), log_id.into(), log_ids_json.into(), Utc::now().into()],
        ))
        .await?;
    if inserted.rows_affected() == 0 {
        txn.rollback().await?;
        return Ok(false);
    }

    let recipients = alert_recipients(&txn, project_id).await?;
    // project_key 快照（通知深链 + webhook 项目匹配）；项目已删则退化为平台级事件
    let project_key = match project_id {
        Some(pid) => projects::Entity::find_by_id(pid).one(&txn).await?.map(|p| p.project_key),
        None => None,
    };
    crate::modules::notifications::service::notify_alert(&txn, &recipients, summary.to_owned(), task_key.map(str::to_owned), project_key, log_id, Some(level)).await?;
    txn.commit().await?;
    Ok(true)
}

/// 接收人展开（§4.3）：全部 active 超管 ∪（事件有 project_id 时）项目 manager；
/// manager 查不到时仅超管兜底。
#[cfg(feature = "enterprise")]
async fn alert_recipients<C>(conn: &C, project_id: Option<Uuid>) -> Result<Vec<Uuid>, sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut ids: Vec<Uuid> = users::Entity::find()
        .filter(users::Column::SystemRole.eq("super_admin"))
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .all(conn)
        .await?
        .into_iter()
        .map(|u| u.id)
        .collect();

    if let Some(pid) = project_id {
        let manager_ids: Vec<Uuid> = project_members::Entity::find()
            .filter(project_members::Column::ProjectId.eq(pid))
            .filter(project_members::Column::Role.eq("manager"))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(conn)
            .await?
            .into_iter()
            .map(|m| m.user_id)
            .collect();
        if !manager_ids.is_empty() {
            let active_managers = users::Entity::find()
                .filter(users::Column::Id.is_in(manager_ids))
                .filter(users::Column::IsActive.eq(true))
                .filter(users::Column::DeletedAt.is_null())
                .all(conn)
                .await?;
            ids.extend(active_managers.into_iter().map(|u| u.id));
        }
    }
    Ok(ids)
}

#[cfg(feature = "enterprise")]
fn level_str(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
        RiskLevel::Critical => "critical",
    }
}
