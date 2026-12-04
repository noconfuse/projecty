//! 排期影响模拟：改一个任务的开始 / 截止日期，会不会把下游任务推晚。
//!
//! 高危变更审批单里的「截止日期 10-30 → 11-10」只是两个日期的对比，用户真正要判断的是
//! 「这一改，依赖它的任务还来不来得及」——所以这里按项目依赖图做一次**前向推演**：
//!
//! 1. 从被改任务出发，沿 `task_dependencies`（被阻塞 → 阻塞方）取可达下游；
//! 2. 每个任务的「计划完成」= 有截止用截止，否则开始 + 工期（开始~截止 或 预估工时/8h）；
//! 3. 下游任务的最早开始被抬到「所有前置里最晚的计划完成」，被抬了就按同样的工期顺延，
//!    差额记成「预计延期 N 天」；
//! 4. 把延期落到里程碑 / 周期上（项目宏观视角）。
//!
//! 规则是**可解释的推演**，不是排程器：不重排负责人、不抢资源，只回答「会不会连锁变晚」。

use std::collections::{HashMap, HashSet, VecDeque};

use chrono::{DateTime, Duration, Utc};
use rust_decimal::prelude::ToPrimitive;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use projecty_entity::{milestones, pending_changes, periods, project_statuses, projects, task_dependencies, task_periods, tasks};

use super::service::{self, TaskError};
use crate::http::extractors::CurrentUser;

#[derive(Debug, Deserialize)]
pub struct ScheduleImpactQuery {
    /// 待审批单：直接按单里的目标日期模拟（优先于 start_at / due_at 参数）。
    pub change_id: Option<Uuid>,
    /// 直接给目标日期（没有审批单时用；不传 = 保持当前值）。
    pub start_at: Option<DateTime<Utc>>,
    pub due_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct ScheduleImpact {
    pub task_key: String,
    pub task_title: String,
    pub project_key: String,
    pub old_start_at: Option<DateTime<Utc>>,
    pub old_due_at: Option<DateTime<Utc>>,
    pub new_start_at: Option<DateTime<Utc>>,
    pub new_due_at: Option<DateTime<Utc>>,
    /// 直接依赖它的任务数（一跳）。
    pub direct_dependents: usize,
    /// 可达下游总数（不含自己）。
    pub downstream_total: usize,
    /// 会被推晚（预计完成晚于原截止）的任务数。
    pub delayed_count: usize,
    /// 最大延期天数（0 = 没有任何任务被推晚）。
    pub max_delay_days: i64,
    /// 自己截止日变化的天数（正 = 延后，负 = 提前；没有目标日期 = None）。
    pub change_days: Option<i64>,
    pub affected: Vec<AffectedTask>,
    pub milestones: Vec<ImpactMilestone>,
    pub periods: Vec<ImpactPeriod>,
    /// 推演说明（没有日期无法量化 / 检测到环等）。
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct AffectedTask {
    pub task_key: String,
    pub title: String,
    pub status_name: String,
    pub status_category: String,
    /// 从被改任务到它的依赖跳数（直接依赖 = 1）。
    pub depth: usize,
    /// 它自己的前置里最晚的计划完成（最早只能在这之后开始）。
    pub ready_at: Option<DateTime<Utc>>,
    pub start_at: Option<DateTime<Utc>>,
    pub due_at: Option<DateTime<Utc>>,
    pub projected_start_at: Option<DateTime<Utc>>,
    pub projected_due_at: Option<DateTime<Utc>>,
    /// 预计完成比原截止晚多少天（向上取整；<= 0 = 仍来得及）。
    pub delay_days: i64,
}

#[derive(Debug, Serialize)]
pub struct ImpactMilestone {
    pub id: Uuid,
    pub name: String,
    pub due_date: chrono::NaiveDate,
    /// 受影响的里程碑任务里最晚的预计完成日期。
    pub projected_due_date: chrono::NaiveDate,
    pub delay_days: i64,
    pub affected_tasks: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ImpactPeriod {
    pub id: Uuid,
    pub name: String,
    pub end_date: chrono::NaiveDate,
    pub projected_end_date: chrono::NaiveDate,
    pub delay_days: i64,
    pub task_keys: Vec<String>,
}

/// 一个任务节点（模拟用，不参与展示的字段也带上）。
struct Node {
    id: Uuid,
    task_key: String,
    title: String,
    start_at: Option<DateTime<Utc>>,
    due_at: Option<DateTime<Utc>>,
    estimated_hours: Option<f64>,
    milestone_id: Option<Uuid>,
    status_id: Uuid,
}

impl Node {
    fn duration(&self) -> Duration {
        if let (Some(s), Some(d)) = (self.start_at, self.due_at) {
            let span = d - s;
            return if span > Duration::zero() { span } else { Duration::hours(1) };
        }
        if let Some(h) = self.estimated_hours {
            return Duration::minutes((h * 60.0).round() as i64);
        }
        Duration::days(1)
    }

    /// 计划完成：有截止用截止，否则开始 + 工期；都没有 ⇒ None（无法量化）。
    fn planned_finish(&self) -> Option<DateTime<Utc>> {
        self.due_at.or_else(|| self.start_at.map(|s| s + self.duration()))
    }
}

/// 从待审批单的原始 payload 里取排期字段（字段缺失 = 不改；显式 null = 清空）。
fn date_patch(payload: Option<&serde_json::Value>, key: &str) -> Option<Option<DateTime<Utc>>> {
    let v = payload?.get(key)?;
    if v.is_null() {
        return Some(None);
    }
    serde_json::from_value::<DateTime<Utc>>(v.clone()).ok().map(Some)
}

pub async fn compute(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, query: ScheduleImpactQuery) -> Result<ScheduleImpact, TaskError> {
    let task = service::find_task(db, task_key, false).await?;
    let project = projects::Entity::find_by_id(task.project_id)
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TaskError::NotFound)?;
    if !service::user_can_read_project(db, current_user, project.id).await.map_err(TaskError::Database)? {
        return Err(TaskError::Forbidden);
    }

    // ── 目标排期：审批单里的目标值 > 显式参数 > 保持现值 ──
    let mut new_start = task.start_at;
    let mut new_due = task.due_at;
    let mut notes = Vec::new();
    if let Some(change_id) = query.change_id {
        let change = pending_changes::Entity::find_by_id(change_id).one(db).await?.ok_or(TaskError::NotFound)?;
        if change.task_id != task.id {
            return Err(TaskError::InvalidInput("审批单不属于这个任务".to_owned()));
        }
        if change.requester_user_id != current_user.user_id && !current_user.system_role.is_super_admin() {
            return Err(TaskError::Forbidden);
        }
        if let Some(v) = date_patch(Some(&change.payload), "start_at") {
            new_start = v;
        }
        if let Some(v) = date_patch(Some(&change.payload), "due_at") {
            new_due = v;
        }
    } else {
        if let Some(v) = query.start_at {
            new_start = Some(v);
        }
        if let Some(v) = query.due_at {
            new_due = Some(v);
        }
    }

    // ── 项目快照 ──
    let rows = tasks::Entity::find()
        .filter(tasks::Column::ProjectId.eq(project.id))
        .filter(tasks::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let statuses: HashMap<Uuid, project_statuses::Model> = project_statuses::Entity::find()
        .filter(project_statuses::Column::ProjectId.eq(project.id))
        .all(db)
        .await?
        .into_iter()
        .map(|s| (s.id, s))
        .collect();

    let mut nodes: HashMap<Uuid, Node> = HashMap::new();
    for r in rows {
        nodes.insert(
            r.id,
            Node {
                id: r.id,
                task_key: r.task_key,
                title: r.title,
                start_at: r.start_at,
                due_at: r.due_at,
                estimated_hours: r.estimated_hours.and_then(|h| h.to_f64()),
                milestone_id: r.milestone_id,
                status_id: r.status_id,
            },
        );
    }
    let Node { id: source_id, .. } = &nodes[&task.id];

    // ── 依赖边：前置 → 下游 ──
    let edges = task_dependencies::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .filter(|e| nodes.contains_key(&e.task_id) && nodes.contains_key(&e.depends_on_task_id));
    let mut dependents: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let mut prerequisites: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for e in edges {
        dependents.entry(e.depends_on_task_id).or_default().push(e.task_id);
        prerequisites.entry(e.task_id).or_default().push(e.depends_on_task_id);
    }

    let is_closed = |id: &Uuid| -> bool {
        nodes
            .get(id)
            .and_then(|n| statuses.get(&n.status_id))
            .map(|s| matches!(s.category.as_str(), "done" | "canceled"))
            .unwrap_or(false)
    };

    // ── 前向推演 ──
    // 源任务的新完成时刻 = 新截止（没有截止就用新开始 + 工期）。
    let source = &nodes[source_id];
    let source_finish = new_due.or_else(|| {
        new_start.map(|s| {
            let mut n = Node {
                id: source.id,
                task_key: source.task_key.clone(),
                title: source.title.clone(),
                start_at: None,
                due_at: None,
                estimated_hours: source.estimated_hours,
                milestone_id: None,
                status_id: source.status_id,
            };
            n.start_at = Some(s);
            s + n.duration()
        })
    });
    if source_finish.is_none() {
        notes.push("这个任务没有开始 / 截止日期，也没有预估工时 —— 无法模拟它会推晚下游多少".to_owned());
    }

    // 受影响任务：id → (最晚的预计完成, 深度)
    let mut projected_finish: HashMap<Uuid, DateTime<Utc>> = HashMap::new();
    if let Some(f) = source_finish {
        projected_finish.insert(*source_id, f);
    }
    let mut depth: HashMap<Uuid, usize> = HashMap::new();
    depth.insert(*source_id, 0);
    let mut queue: VecDeque<Uuid> = VecDeque::from([*source_id]);
    let mut expanded: HashSet<Uuid> = HashSet::from([*source_id]);

    while let Some(cur) = queue.pop_front() {
        let Some(next) = dependents.get(&cur) else {
            continue;
        };
        let cur_depth = depth.get(&cur).copied().unwrap_or(0);
        for d in next {
            if *d == *source_id || is_closed(d) {
                continue;
            }
            if !expanded.insert(*d) {
                continue;
            }
            let node = &nodes[d];
            let ready = prerequisites
                .get(d)
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    if let Some(f) = projected_finish.get(p) {
                        return Some(*f);
                    }
                    nodes.get(p).and_then(|n| n.planned_finish())
                })
                .max();

            let mut finish = node.planned_finish();
            if let Some(ready) = ready {
                let dur = node.duration();
                let start0 = node.start_at;
                let projected_start = match start0 {
                    Some(s) if s >= ready => s,
                    Some(_) => ready,
                    None => ready,
                };
                let projected_due = match (node.due_at, start0) {
                    // 有原排期：整体顺延（开始被推后多少，截止推后多少）
                    (Some(due), Some(s)) => due + (projected_start - s).max(Duration::zero()),
                    // 没有开始只有截止：最早完成 = ready + 工期，撞线才推
                    (Some(due), None) => (ready + dur).max(due),
                    // 没有截止：用 ready + 工期
                    (None, _) => projected_start + dur,
                };
                finish = Some(projected_due);
            }
            if let Some(f) = finish {
                projected_finish.insert(*d, f);
                depth.insert(*d, cur_depth + 1);
                queue.push_back(*d);
            }
        }
    }

    // ── 受影响任务明细 ──
    let mut affected: Vec<AffectedTask> = Vec::new();
    for (id, f) in &projected_finish {
        if *id == *source_id {
            continue;
        }
        let Some(node) = nodes.get(id) else { continue };
        let status = statuses.get(&node.status_id);
        let projected_due = if node.due_at.is_some() { Some(*f) } else { None };
        let delay_days = match (node.due_at, projected_due) {
            (Some(old), Some(new)) => ceil_days(new - old),
            _ => 0,
        };
        let ready_at = prerequisites
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                if let Some(f) = projected_finish.get(p) {
                    Some(*f)
                } else {
                    nodes.get(p).and_then(|n| n.planned_finish())
                }
            })
            .max();
        affected.push(AffectedTask {
            task_key: node.task_key.clone(),
            title: node.title.clone(),
            status_name: status.map(|s| s.name.clone()).unwrap_or_default(),
            status_category: status.map(|s| s.category.clone()).unwrap_or_default(),
            depth: depth.get(id).copied().unwrap_or(1),
            ready_at,
            start_at: node.start_at,
            due_at: node.due_at,
            projected_start_at: match (node.start_at, ready_at) {
                (Some(s), Some(r)) => Some(s.max(r)),
                (s, r) => s.or(r),
            },
            projected_due_at: projected_due,
            delay_days,
        });
    }
    affected.sort_by(|a, b| b.delay_days.cmp(&a.delay_days).then(a.depth.cmp(&b.depth)).then(a.task_key.cmp(&b.task_key)));

    // ── 里程碑 / 周期：把延期落到项目宏观节点上 ──
    let mut ms_acc: HashMap<Uuid, (chrono::NaiveDate, Vec<String>)> = HashMap::new();
    let mut period_acc: HashMap<Uuid, (chrono::NaiveDate, Vec<String>)> = HashMap::new();
    let affected_set: HashSet<Uuid> = projected_finish.keys().copied().collect();
    if !affected_set.is_empty() {
        let links = task_periods::Entity::find()
            .filter(task_periods::Column::TaskId.is_in(affected_set.iter().copied().collect::<Vec<_>>()))
            .all(db)
            .await?;
        for (id, f) in &projected_finish {
            let Some(node) = nodes.get(id) else { continue };
            if let Some(m) = node.milestone_id {
                let date = f.date_naive();
                let entry = ms_acc.entry(m).or_insert((date, Vec::new()));
                if date > entry.0 {
                    entry.0 = date;
                }
                entry.1.push(node.task_key.clone());
            }
        }
        for link in links {
            if link.deferred_at.is_some() {
                continue;
            }
            let Some(f) = projected_finish.get(&link.task_id) else {
                continue;
            };
            let Some(node) = nodes.get(&link.task_id) else {
                continue;
            };
            let date = f.date_naive();
            let entry = period_acc.entry(link.period_id).or_insert((date, Vec::new()));
            if date > entry.0 {
                entry.0 = date;
            }
            entry.1.push(node.task_key.clone());
        }
    }

    let mut milestone_impacts = Vec::new();
    if !ms_acc.is_empty() {
        let rows = milestones::Entity::find()
            .filter(milestones::Column::Id.is_in(ms_acc.keys().copied().collect::<Vec<_>>()))
            .filter(milestones::Column::DeletedAt.is_null())
            .all(db)
            .await?;
        for m in rows {
            let Some(due) = m.due_date else { continue };
            let Some((projected, keys)) = ms_acc.get(&m.id) else {
                continue;
            };
            let delay = (*projected - due).num_days();
            if delay <= 0 {
                // 仍来得及：不列进风险清单（面板只关心会被撞线的）。
                // 达成与否不参与筛选：达成是关联任务的派生结果，只反映「现在完成得怎样」，
                // 不改变「这次改日期会不会把里程碑撞线」这个推演结论；与周期的判断同口径。
                continue;
            }
            milestone_impacts.push(ImpactMilestone {
                id: m.id,
                name: m.name,
                due_date: due,
                projected_due_date: *projected,
                delay_days: delay.max(0),
                affected_tasks: keys.clone(),
            });
        }
        milestone_impacts.sort_by(|a, b| b.delay_days.cmp(&a.delay_days));
    }

    let mut period_impacts = Vec::new();
    if !period_acc.is_empty() {
        let rows = periods::Entity::find()
            .filter(periods::Column::Id.is_in(period_acc.keys().copied().collect::<Vec<_>>()))
            .filter(periods::Column::DeletedAt.is_null())
            .all(db)
            .await?;
        for p in rows {
            let Some(end) = p.end_date else { continue };
            let Some((projected, keys)) = period_acc.get(&p.id) else {
                continue;
            };
            let delay = (*projected - end).num_days();
            if delay <= 0 {
                continue;
            }
            period_impacts.push(ImpactPeriod {
                id: p.id,
                name: p.name,
                end_date: end,
                projected_end_date: *projected,
                delay_days: delay,
                task_keys: keys.clone(),
            });
        }
        period_impacts.sort_by(|a, b| b.delay_days.cmp(&a.delay_days));
    }

    let delayed_count = affected.iter().filter(|a| a.delay_days > 0).count();
    let max_delay_days = affected
        .iter()
        .map(|a| a.delay_days)
        .chain(milestone_impacts.iter().map(|m| m.delay_days))
        .chain(period_impacts.iter().map(|p| p.delay_days))
        .max()
        .unwrap_or(0);
    let direct_dependents = dependents.get(source_id).map(|v| v.iter().filter(|id| !is_closed(id)).count()).unwrap_or(0);
    let change_days = match (task.due_at, new_due) {
        (Some(a), Some(b)) => Some(ceil_days(b - a)),
        _ => None,
    };
    if dependents.get(source_id).is_none() {
        notes.push("没有任务依赖它 —— 这次排期变化不会连锁到别的任务".to_owned());
    }

    Ok(ScheduleImpact {
        task_key: task.task_key,
        task_title: task.title,
        project_key: project.project_key,
        old_start_at: task.start_at,
        old_due_at: task.due_at,
        new_start_at: new_start,
        new_due_at: new_due,
        direct_dependents,
        downstream_total: affected.len(),
        delayed_count,
        max_delay_days,
        change_days,
        affected,
        milestones: milestone_impacts,
        periods: period_impacts,
        notes,
    })
}

fn ceil_days(d: Duration) -> i64 {
    let secs = d.num_seconds() as f64;
    (secs / 86_400.0).ceil() as i64
}
