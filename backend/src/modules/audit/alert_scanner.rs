//! 风险告警扫描 worker（docs/16 §4.1，三期-b）。
//!
//! 异常检测是查询时实时计算（docs/14 §5 不物化），告警必须新增周期扫描：
//! 每 60s 拉近 30min 窗口——
//!   A 系列：anomalies::detect（超管 scope）过滤 high+
//!   H 系列：窗口内 success 日志逐条 risk::evaluate，过滤 high/critical
//! 每条命中经 alert_events 去重（PK 冲突即已报过），未报过则插 notifications
//! （risk_alert，接收人 = active 超管 ∪ 项目 manager）并入队 webhook alert.raised。
//! 扫描窗口 > 轮询间隔，重叠部分由 alert_events 去重兜底，不漏不重。


use chrono::Utc;
use projecty_entity::{milestones, projects};
use sea_orm::{ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QueryFilter, Statement, TransactionTrait};
use uuid::Uuid;

// A/H 系列风险告警的企业版依赖：社区版不编译这些导入。

const POLL_INTERVAL_SECS: u64 = 60;
#[cfg(feature = "enterprise")]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../private-enterprise/include/audit/alert_scanner.rs"));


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
    { fired = scan_risk_alerts(db, fired).await?; }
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

