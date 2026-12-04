//! 站内通知：触发动作在各自 service 的事务内同步写入，前端轮询拉取。
//! 不依赖任何中间件；文案写入时快照，任务后续改名不影响历史展示。
use chrono::{DateTime, Utc};
use projecty_entity::{notifications, project_members, tasks, users};
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::http::extractors::CurrentUser;

#[derive(Debug, thiserror::Error)]
pub enum NotificationError {
    #[error("通知不存在")]
    NotFound,
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

/// 通知类型常量：创建、分配、指定评审、评论、状态流转、@提及、删除、**前置清完可开工**、风险告警、文档变更。
pub const KIND_CREATED: &str = "created";
pub const KIND_ASSIGNED: &str = "assigned";
pub const KIND_REVIEW_REQUESTED: &str = "review_requested";
pub const KIND_COMMENTED: &str = "commented";
pub const KIND_STATUS_CHANGED: &str = "status_changed";
pub const KIND_MENTIONED: &str = "mentioned";
pub const KIND_DELETED: &str = "deleted";
/// 任务被**恢复**（`restore`）。收件人 = 任务相关人 ∪ 项目负责人（与删除对称）。
pub const KIND_RESTORED: &str = "restored";
/// 前置任务**全部**完成，被阻塞的任务可以开工了（projecty-agent/docs/23 §7.7）。
pub const KIND_UNBLOCKED: &str = "unblocked";
/// 前置任务**回退**（离开「完成类」）⇒ 被阻塞的任务重新被压上石头，提醒其负责人产出依据可能变化。
/// 与 `unblocked` 对称的反向信号：开工有人叫，返工也该有人叫。
pub const KIND_REBLOCKED: &str = "reblocked";
/// 主任务的**全部子任务已完成** ⇒ 提醒主任务负责人去填交接单、推进评审。
/// 待办提醒语义：**不排除操作者本人**（负责人自己完成最后一个子任务也要被叫起来）。
pub const KIND_PARENT_READY: &str = "parent_ready";
/// 周期开启 / 关闭（projecty-agent/docs/23 §7.8）。**没有任务上下文**，深链靠 `project_key`。
pub const KIND_PERIOD_STARTED: &str = "period_started";
pub const KIND_PERIOD_CLOSED: &str = "period_closed";
/// 周期内任务全部完成 ⇒ 建议负责人关闭周期（决策权在人，系统不自动关闭）。
pub const KIND_PERIOD_CLOSE_SUGGESTED: &str = "period_close_suggested";
/// 里程碑达成 / 到期（projecty-agent/docs/23 §7.8）。同上。
pub const KIND_MILESTONE_REACHED: &str = "milestone_reached";
pub const KIND_MILESTONE_DUE: &str = "milestone_due";
pub const KIND_RISK_ALERT: &str = "risk_alert";
/// 文档变更（docs/15 §7）：接收人 = 关联任务的负责人 + 评审人 + 项目负责人。
/// 深链目标是**文档**（`wiki_id`），`task_key` 恒为 None。
pub const KIND_DOC_CHANGED: &str = "doc_changed";
/// 文档里的行被批注 / 批注被解决（`wiki::annotations`）：接收人 = 被批注行的**作者**
/// （blame 归因，「最后动过这行的人」即该行现在的负责人；兜底 = 文档创建者）。
/// 深链目标是**文档**（`wiki_id`），`task_key` 恒为 None。
pub const KIND_ANNOTATED: &str = "annotated";
/// 任务被**改**：字段变更（标题/描述/优先级/类型/开始·截止日期/里程碑/预估工时）或**改派**。
/// 收件人 = `task_audience`（改派时额外通知**原负责人**）。
pub const KIND_UPDATED: &str = "updated";
/// 任务被**顺延**到下一个周期（`defer_task`）。收件人 = `task_audience`。
pub const KIND_DEFERRED: &str = "deferred";
/// 被**加入项目**（`projects::service::add_member`）。**没有任务上下文**，深链靠 `project_key`。
pub const KIND_PROJECT_ADDED: &str = "project_added";
/// L2 高危变更待审批（`tasks::pending_change::submit`）。收件人 = key 属主 + 项目负责人。
/// 直插（含操作者本人，仿 `notify_parent_ready`）；**不产生 webhook 事件**。
pub const KIND_CHANGE_APPROVAL_REQUESTED: &str = "change_approval_requested";
/// L2 高危变更被批准（`tasks::pending_change::approve`）。收件人 = 发起人。
pub const KIND_CHANGE_APPROVED: &str = "change_approved";
/// L2 高危变更被拒绝（`tasks::pending_change::reject`）。收件人 = 发起人。
pub const KIND_CHANGE_REJECTED: &str = "change_rejected";

/// risk_alert 的触发人固定显示名（系统巡检，非真实用户）。
pub const ALERT_ACTOR_NAME: &str = "系统";

/// 后台扫描器（无真人操作者）产生的通知的固定显示名。
/// 目前用于「任务可以开工了」的补发（`tasks::service::scan_start_due`）。
pub const SYSTEM_ACTOR_NAME: &str = "系统";

/// 收件人在本任务里的角色（projecty-agent/docs/23 §7.6）。写进 `notifications.recipient_role`，
/// 随事件通道发给 `agentd`，让运行器能区分「轮到我了」与「只是通知我」。
pub const ROLE_ASSIGNEE: &str = "assignee";
pub const ROLE_REVIEWER: &str = "reviewer";
pub const ROLE_REPORTER: &str = "reporter";
pub const ROLE_OTHER: &str = "other";

/// 算「这个人在这条任务里是什么角色」。
///
/// ⚠️ 顺序即优先级：**一人多角时取更「要动手」的那个** —— 负责人 > 评审人 > 创建人。
/// （负责人和评审人常是同一个人，那时该按「负责人」看待。）
/// pub(crate)：L2 审批单（pending_change）直插通知时复用同一口径。
pub(crate) fn recipient_role_of(task: &tasks::Model, user_id: Uuid) -> &'static str {
    if task.assignee_id == Some(user_id) {
        ROLE_ASSIGNEE
    } else if task.reviewer_id == Some(user_id) {
        ROLE_REVIEWER
    } else if task.reporter_id == user_id {
        ROLE_REPORTER
    } else {
        ROLE_OTHER
    }
}

#[derive(Debug, Serialize)]
pub struct NotificationView {
    pub id: Uuid,
    pub r#type: String,
    /// 触发人的展示名（落库快照）。 agentd 的「需要处理」入口要拼上下文，缺了它文案里没有「人」。
    pub actor_name: String,
    pub summary: String,
    pub task_key: Option<String>,
    pub project_key: Option<String>,
    /// 文档变更通知的深链目标（前端优先于 task_key 用它跳转）。任务类通知为 None。
    pub wiki_id: Option<Uuid>,
    /// 告警通知（risk_alert）的深链目标日志 id：前端点击后落到审计列表并打开该日志详情。
    pub log_id: Option<Uuid>,
    /// 风险告警等级快照（low/medium/high/critical）；仅 risk_alert 有值。
    pub risk_level: Option<String>,
    /// 收件人在这条任务里的角色（`assignee`/`reviewer`/`reporter`/`other`）；
    /// 「需要你处理」的判定要看它（`actionable_condition`），见 projecty-agent/docs/23 §7.6。
    pub recipient_role: Option<String>,
    pub read_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct NotificationListResponse {
    pub items: Vec<NotificationView>,
    pub page: u64,
    pub page_size: u64,
    pub total: u64,
    pub unread_count: u64,
}

#[derive(Debug, Deserialize)]
pub struct ListNotificationsQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    pub unread_only: Option<bool>,
    /// 只要「轮到我了」那批（= 无人值守运行器会拿到的事件集）。agentd 的
    /// 「需要处理」入口用它把同一个通知列表过滤成旧「待办事项」的等价物。
    pub actionable_only: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct UnreadCountResponse {
    pub count: u64,
}

/// 在触发动作的同一事务内写入通知 + Webhook deliveries。
/// 接收人去重、排除操作者本人。
/// task 与 project 的 key/名称由调用方在事务外取好传入，保证快照一致。
#[allow(clippy::too_many_arguments)]
pub async fn notify<C>(
    conn: &C,
    recipient_ids: &[Uuid],
    actor: &CurrentUser,
    actor_display_name: &str,
    task: &tasks::Model,
    project_key: &str,
    kind: &str,
    summary: String,
) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    notify_as(conn, recipient_ids, actor.user_id, actor_display_name, task, project_key, kind, summary).await
}

/// 与 `notify()` **完全同口径**，只是按 `actor_id` 而不是 `&CurrentUser`。
///
/// 后台扫描器（没有 HTTP 请求、拿不到 `CurrentUser`）用它 —— 例如「任务可以开工了」的补发。
/// 与 `notify_doc_changed` 收窄成 `Uuid` 是同一个理由：这里只用到 `user_id`（排除操作者本人）。
#[allow(clippy::too_many_arguments)]
pub async fn notify_as<C>(conn: &C, recipient_ids: &[Uuid], actor_id: Uuid, actor_display_name: &str, task: &tasks::Model, project_key: &str, kind: &str, summary: String) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut seen = std::collections::HashSet::new();
    let now = Utc::now();
    for user_id in recipient_ids {
        // 不通知操作者自己,同一次动作同一接收人只发一条。
        if *user_id == actor_id || !seen.insert(*user_id) {
            continue;
        }
        notifications::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(*user_id),
            r#type: Set(kind.to_owned()),
            actor_name: Set(actor_display_name.to_owned()),
            task_key: Set(Some(task.task_key.clone())),
            project_key: Set(Some(project_key.to_owned())),
            wiki_id: Set(None),
            log_id: Set(None),
            summary: Set(summary.clone()),
            recipient_role: Set(Some(recipient_role_of(task, *user_id).to_owned())),
            risk_level: Set(None),
            read_at: Set(None),
            created_at: Set(now),
        }
        .insert(conn)
        .await?;
    }

    // 事务内同步入队 Webhook deliveries（失败不阻断主流程，因 worker 会重试）
    let event_type = notification_kind_to_event(kind);
    if let Some(et) = event_type {
        let payload = serde_json::json!({
            "event_type": et,
            "project_key": project_key,
            "task_key": task.task_key,
            "actor": actor_display_name,
            "actor_id": actor_id.to_string(),
            "summary": summary,
            "created_at": now.to_rfc3339(),
        });
        // 吞掉 webhook 入队的错误——不影响通知写入
        let _ = crate::modules::webhooks::worker::enqueue_deliveries_for_event(conn, et, project_key, payload).await;
    }

    // 邮件外发（docs/19）：复用本事件接收人，命中邮件偏好的逐人入队。失败静默。
    let _ = crate::modules::email::service::enqueue_email(conn, recipient_ids, kind, Some(project_key), Some(&task.task_key), None, &summary, now).await;

    Ok(())
}

/// 「主任务的全部子任务已完成」提醒（`KIND_PARENT_READY`）。
///
/// 与 `notify()` 的关键差别：**不排除操作者本人**。这是**待办提醒**语义 ——
/// 负责人拆给自己做的子任务完成后，他正是需要被提醒去填交接单、推进主任务评审的人；
/// 通用「不通知操作者」的防环（`if *user_id == actor_id`）会把这条掐掉，agentd 也不会被叫起来。
/// 去重（同主任务只提醒一次）由调用方在触发前查 `notifications` 表完成。
/// 仍走 webhook（`task.parent_ready`）与邮件，与其它任务类通知同口径。
pub async fn notify_parent_ready<C>(conn: &C, recipient_id: Uuid, actor_display_name: &str, parent: &tasks::Model, project_key: &str, summary: String) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let now = Utc::now();
    notifications::ActiveModel {
        id: Set(Uuid::now_v7()),
        user_id: Set(recipient_id),
        r#type: Set(KIND_PARENT_READY.to_owned()),
        actor_name: Set(actor_display_name.to_owned()),
        task_key: Set(Some(parent.task_key.clone())),
        project_key: Set(Some(project_key.to_owned())),
        wiki_id: Set(None),
        log_id: Set(None),
        summary: Set(summary.clone()),
        recipient_role: Set(Some(recipient_role_of(parent, recipient_id).to_owned())),
        risk_level: Set(None),
        read_at: Set(None),
        created_at: Set(now),
    }
    .insert(conn)
    .await?;

    let event_type = notification_kind_to_event(KIND_PARENT_READY);
    if let Some(et) = event_type {
        let payload = serde_json::json!({
            "event_type": et,
            "project_key": project_key,
            "task_key": parent.task_key,
            "actor": actor_display_name,
            "actor_id": recipient_id.to_string(),
            "summary": summary,
            "created_at": now.to_rfc3339(),
        });
        // 吞掉 webhook 入队的错误——不影响通知写入
        let _ = crate::modules::webhooks::worker::enqueue_deliveries_for_event(conn, et, project_key, payload).await;
    }
    // 邮件外发：跟随站内范围。
    let _ = crate::modules::email::service::enqueue_email(conn, &[recipient_id], KIND_PARENT_READY, Some(project_key), Some(&parent.task_key), None, &summary, now).await;
    Ok(())
}

/// 文档变更通知（docs/15 §7）。与 `notify()` 的差别有两点：
/// ① 接收人来自**多条**关联任务（外加项目负责人），不是一个任务的 audience；
/// ② 深链目标是**文档** ⇒ `task_key` 留空、`wiki_id` 填上（前端优先按 `wiki_id` 跳）。
/// 去重与「不通知操作者本人」与 `notify()` 同口径。
///
/// ⚠️ 文档变更**不产生 webhook 事件**（`notification_kind_to_event` 对它返回 None），
/// 与「只有任务类事件才发 webhook」的既有约定一致。
pub async fn notify_doc_changed<C>(
    conn: &C,
    recipient_ids: &[Uuid],
    // ⚠️ 收 `Uuid` 而不是 `&CurrentUser`：协作路径（`collab.rs` 会话收尾）手上只有 user_id，
    //    没有 CurrentUser。这里只用到 `user_id`（排除操作者本人），所以收窄成 Uuid 即可。
    actor_id: Uuid,
    actor_display_name: &str,
    project_key: &str,
    wiki_id: Uuid,
    summary: String,
) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut seen = std::collections::HashSet::new();
    let now = Utc::now();
    let mut delivered: Vec<Uuid> = Vec::new();
    for user_id in recipient_ids {
        if *user_id == actor_id || !seen.insert(*user_id) {
            continue;
        }
        delivered.push(*user_id);
        notifications::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(*user_id),
            r#type: Set(KIND_DOC_CHANGED.to_owned()),
            actor_name: Set(actor_display_name.to_owned()),
            task_key: Set(None),
            project_key: Set(Some(project_key.to_owned())),
            wiki_id: Set(Some(wiki_id)),
            log_id: Set(None),
            risk_level: Set(None),
            summary: Set(summary.clone()),
            recipient_role: Set(None),
            read_at: Set(None),
            created_at: Set(now),
        }
        .insert(conn)
        .await?;
    }

    // 邮件外发（docs/19）：复用同一批接收人。失败静默，不拖垮站内通知。
    // ⚠️ 传 `delivered`（已排除操作者本人）—— 自己改的文档不必给自己发邮件。
    let _ = crate::modules::email::service::enqueue_email(
        conn,
        &delivered,
        crate::modules::email::service::KIND_DOC_CHANGED,
        Some(project_key),
        None,
        Some(wiki_id),
        &summary,
        now,
    )
    .await;

    Ok(())
}

/// 文档正文里 @某人（docs/15 §9.7）。与 `notify_doc_changed` 同族：深链目标是**文档**
/// （`wiki_id`），`task_key` 恒为 None；去重与「不通知操作者本人」同口径。
///
/// 类型复用 `KIND_MENTIONED` —— 前端 `notifications/+page.svelte` 的 `typeMeta` 里本来就有
/// `mentioned` 的 `@` 图标与「提及」文案。
/// ⚠️ 有意**不**走 `notify()`：那条路会把 `mentioned` 映射成 `task.mentioned` webhook 事件，
///    而文档提及**没有任务上下文**，发出去的 payload 字段是空的。
///    文档类事件一律不发 webhook，与 `notify_doc_changed` 同一口径。
/// ⚠️ 也不入邮件队列：`enqueue_for_doc_notify` 的文案是「文档变更」，套在提及上会误导。
pub async fn notify_doc_mentioned<C>(conn: &C, recipient_ids: &[Uuid], actor_id: Uuid, actor_display_name: &str, wiki_id: Uuid, summary: String) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut seen = std::collections::HashSet::new();
    let now = Utc::now();
    let mut delivered: Vec<Uuid> = Vec::new();
    for user_id in recipient_ids {
        if *user_id == actor_id || !seen.insert(*user_id) {
            continue;
        }
        delivered.push(*user_id);
        notifications::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(*user_id),
            r#type: Set(KIND_MENTIONED.to_owned()),
            actor_name: Set(actor_display_name.to_owned()),
            task_key: Set(None),
            project_key: Set(None),
            wiki_id: Set(Some(wiki_id)),
            log_id: Set(None),
            risk_level: Set(None),
            summary: Set(summary.clone()),
            recipient_role: Set(None),
            read_at: Set(None),
            created_at: Set(now),
        }
        .insert(conn)
        .await?;
    }
    // 邮件外发（docs/19，2026-10-11 补）：文档 @ 也是「和自己直接相关」，按「邮件范围 = 站内范围」
    // 的口径必须发邮件。⚠️ 用**单独的 kind** `doc_mentioned`：站内复用 `mentioned`，
    // 但邮件标题要写「文档提到了你」而不是「任务 X 提到了你」。
    let _ = crate::modules::email::service::enqueue_email(conn, &delivered, crate::modules::email::service::KIND_DOC_MENTIONED, None, None, Some(wiki_id), &summary, now).await;
    Ok(())
}

/// 文档里的行被批注（`wiki::annotations::create`）：接收人 = 被批注行的**作者**。
/// 与 `notify_doc_mentioned` 同族：深链是文档（`wiki_id`）、无任务上下文、**不发 webhook**。
/// 站内用 `KIND_ANNOTATED`（前端有「批注」图标与深链）；邮件用单独 kind `doc_annotated`，
/// 给出「批注了你写的行」的标题，而不是套「提到了你」。
pub async fn notify_doc_annotated<C>(conn: &C, recipient_ids: &[Uuid], actor_id: Uuid, actor_display_name: &str, wiki_id: Uuid, summary: String) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut seen = std::collections::HashSet::new();
    let now = Utc::now();
    let mut delivered: Vec<Uuid> = Vec::new();
    for user_id in recipient_ids {
        if *user_id == actor_id || !seen.insert(*user_id) {
            continue;
        }
        delivered.push(*user_id);
        notifications::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(*user_id),
            r#type: Set(KIND_ANNOTATED.to_owned()),
            actor_name: Set(actor_display_name.to_owned()),
            task_key: Set(None),
            project_key: Set(None),
            wiki_id: Set(Some(wiki_id)),
            log_id: Set(None),
            risk_level: Set(None),
            summary: Set(summary.clone()),
            recipient_role: Set(None),
            read_at: Set(None),
            created_at: Set(now),
        }
        .insert(conn)
        .await?;
    }
    // 邮件外发：批注 = 直接点到你写的行，与 @提及 同级（「邮件范围 = 站内范围」）。
    let _ = crate::modules::email::service::enqueue_email(conn, &delivered, crate::modules::email::service::KIND_DOC_ANNOTATED, None, None, Some(wiki_id), &summary, now).await;
    Ok(())
}

/// 「批注被**解决**」回告批注作者时写进 `recipient_role` 的值：**复用 `reporter`**
/// （批注作者就是「报告问题的人」）。`actionable_condition` 据此把它挡在可执行集外 ——
/// 解决回告是「通知你一声」，不该拉起 agent；「创建批注 → 行作者」恒为 `NULL`，放行。
pub const ROLE_ANNOTATION_AUTHOR: &str = ROLE_REPORTER;

/// 批注被**解决**回告批注作者（`wiki::annotations::set_resolved`）。
/// **只发站内、不发邮件**——「你提的问题被处理了」叫一声就够，不值得一封邮件。
/// 恢复批注（resolved=false）与删除不通知（安静优先）。
pub async fn notify_annotation_resolved<C>(conn: &C, author_id: Uuid, actor_id: Uuid, actor_display_name: &str, wiki_id: Uuid, summary: String) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    if author_id == actor_id {
        return Ok(());
    }
    notifications::ActiveModel {
        id: Set(Uuid::now_v7()),
        user_id: Set(author_id),
        r#type: Set(KIND_ANNOTATED.to_owned()),
        actor_name: Set(actor_display_name.to_owned()),
        task_key: Set(None),
        project_key: Set(None),
        wiki_id: Set(Some(wiki_id)),
        log_id: Set(None),
        risk_level: Set(None),
        summary: Set(summary),
        recipient_role: Set(Some(ROLE_ANNOTATION_AUTHOR.to_owned())),
        read_at: Set(None),
        created_at: Set(Utc::now()),
    }
    .insert(conn)
    .await?;
    Ok(())
}

/// 风险告警通知（docs/16 §4.3）：与 notify() 不同——无任务上下文、不排除操作者
/// （触发者是系统），接收人由 alert_scanner 展开（active 超管 ∪ 项目 manager）后传入。
/// 接收人去重、逐人插行，同一连接内入队 webhook delivery（alert.raised）。
/// `log_id`：H 系列静态风险告警的载体日志 id（前端深链到审计列表详情）；A 系列聚合异常传 None。
pub async fn notify_alert<C>(
    conn: &C,
    recipient_ids: &[Uuid],
    summary: String,
    task_key: Option<String>,
    project_key: Option<String>,
    log_id: Option<Uuid>,
    risk_level: Option<&str>,
) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut seen = std::collections::HashSet::new();
    let now = Utc::now();
    for user_id in recipient_ids {
        if !seen.insert(*user_id) {
            continue;
        }
        notifications::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(*user_id),
            r#type: Set(KIND_RISK_ALERT.to_owned()),
            actor_name: Set(ALERT_ACTOR_NAME.to_owned()),
            task_key: Set(task_key.clone()),
            project_key: Set(project_key.clone()),
            wiki_id: Set(None),
            log_id: Set(log_id),
            risk_level: Set(risk_level.map(str::to_owned)),
            summary: Set(summary.clone()),
            recipient_role: Set(None),
            read_at: Set(None),
            created_at: Set(now),
        }
        .insert(conn)
        .await?;
    }

    // 同事务入队 webhook（alert.raised）；平台级事件（无 project_key）只投未限定项目的订阅
    let payload = serde_json::json!({
        "event_type": "alert.raised",
        "project_key": project_key,
        "task_key": task_key,
        "actor": ALERT_ACTOR_NAME,
        "summary": summary,
        "created_at": now.to_rfc3339(),
    });
    let enqueue_result = match &project_key {
        Some(pk) => crate::modules::webhooks::worker::enqueue_deliveries_for_event(conn, "alert.raised", pk, payload).await,
        None => crate::modules::webhooks::worker::enqueue_deliveries_for_platform_event(conn, "alert.raised", payload).await,
    };
    // 吞掉 webhook 入队错误——不影响通知写入
    let _ = enqueue_result;

    // 邮件外发（docs/19）：风险告警接收人（超管 ∪ 项目 manager）同样走邮箱。失败静默。
    let _ = crate::modules::email::service::enqueue_email(
        conn,
        recipient_ids,
        crate::modules::email::service::KIND_RISK_ALERT,
        project_key.as_deref(),
        task_key.as_deref(),
        None,
        &summary,
        now,
    )
    .await;

    Ok(())
}

/// 没有任务上下文的事件（周期 / 里程碑，projecty-agent/docs/23 §7.8）。
///
/// 深链靠 `project_key` —— 前端通知页按 `type` 跳到项目下的周期页 / 里程碑页，
/// 所以 `task_key` 与 `wiki_id` 恒为 `None`（**不需要**给 `notifications` 加新列）。
///
/// ⚠️ 三条边界都是**有意**的：
/// - **不发 webhook**：词表是 `task.*` + `alert.raised`（docs/13）；
/// - **不入邮件队列**：`enqueue_for_notify` 需要一个 `tasks::Model`，这里没有任务；
///   这类是站内工作流信号（周期开关 / 里程碑节点），站内可见即可；
/// - **agent 不会因它被拉起**：事件名恒为 `None`（未进 `notification_kind_to_event`），
///   运行器 `dispatch` 会跳过。将来若要让 agent 对「周期开始」动手，加一条映射即可。
pub async fn notify_project_event<C>(conn: &C, recipient_ids: &[Uuid], actor_id: Uuid, actor_display_name: &str, project_key: &str, kind: &str, summary: String) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    let mut seen = std::collections::HashSet::new();
    let now = Utc::now();
    let mut delivered: Vec<Uuid> = Vec::new();
    for user_id in recipient_ids {
        if *user_id == actor_id || !seen.insert(*user_id) {
            continue;
        }
        delivered.push(*user_id);
        notifications::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(*user_id),
            r#type: Set(kind.to_owned()),
            actor_name: Set(actor_display_name.to_owned()),
            task_key: Set(None),
            project_key: Set(Some(project_key.to_owned())),
            wiki_id: Set(None),
            log_id: Set(None),
            risk_level: Set(None),
            summary: Set(summary.clone()),
            recipient_role: Set(None),
            read_at: Set(None),
            created_at: Set(now),
        }
        .insert(conn)
        .await?;
    }
    // 邮件外发（docs/19，2026-10-11 补）：按「邮件范围 = 站内范围」的口径，这类也该发邮件。
    // 深链用 `project_key`（邮件正文回退到项目页）。
    let _ = crate::modules::email::service::enqueue_email(conn, &delivered, kind, Some(project_key), None, None, &summary, now).await;
    Ok(())
}

/// 项目负责人的 user_id（`project_members.role='manager' AND revoked_at IS NULL`）。
/// 与 `alert_scanner::alert_recipients` 同口径 —— ⚠️ `projects` 表**没有** owner 列。
pub async fn project_manager_ids<C>(conn: &C, project_id: Uuid) -> Result<Vec<Uuid>, sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    Ok(project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project_id))
        .filter(project_members::Column::Role.eq("manager"))
        .filter(project_members::Column::RevokedAt.is_null())
        .all(conn)
        .await?
        .into_iter()
        .map(|member| member.user_id)
        .collect())
}

/// 用户显示名（通知文案快照用）。与 `tasks::service` 里那个私有同名函数同口径；
/// 用户已被删时退回「已注销用户」——**不报错**，通知不该因为取不到名字就整条失败。
pub async fn display_name_of<C>(conn: &C, user_id: Uuid) -> Result<String, sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    Ok(users::Entity::find_by_id(user_id)
        .one(conn)
        .await?
        .map(|user| user.display_name)
        .unwrap_or_else(|| "已注销用户".to_owned()))
}

/// 内部通知 `type` → **对外事件名**（= Webhook 词表 `ALLOWED_EVENTS`：`task.*` + `alert.raised`）。
/// 这是**唯一**的 kind→事件名映射：webhook 入队与 agent 通道（`agent_channel`）都走它，
/// 避免两处词表各写一份、日后漂移。
/// 文档类 kind（`doc_changed`、文档内的 `mentioned`）返回 `None` —— 文档事件不发 webhook。
/// 周期 / 里程碑类（`period_*` / `milestone_*`）也返回 `None`：站内工作流信号，不进 webhook，
/// 也**不进 agent 事件通道的可执行集**（事件名 None ⇒ 运行器跳过，见 `notify_project_event`）。
/// `updated` / `deferred` / `project_added` / `restored` 同理返回 `None`（不加 webhook 词表，见 `ALLOWED_EVENTS`）。
pub fn notification_kind_to_event(kind: &str) -> Option<&'static str> {
    match kind {
        KIND_CREATED => Some("task.created"),
        KIND_ASSIGNED => Some("task.assigned"),
        KIND_REVIEW_REQUESTED => Some("task.review_requested"),
        KIND_COMMENTED => Some("task.commented"),
        KIND_STATUS_CHANGED => Some("task.status_changed"),
        KIND_MENTIONED => Some("task.mentioned"),
        KIND_DELETED => Some("task.deleted"),
        KIND_UNBLOCKED => Some("task.unblocked"),
        KIND_REBLOCKED => Some("task.reblocked"),
        KIND_PARENT_READY => Some("task.parent_ready"),
        KIND_RISK_ALERT => Some("alert.raised"),
        _ => None,
    }
}

/// 「通知 kind（+ 是否文档类）→ 对外事件名」。
///
/// 在 `notification_kind_to_event` 之上补**只给 agent 通道用**的派生：
/// - 文档里的 @人（`mentioned` 且带 `wiki_id`）→ `doc.mentioned`；
/// - 文档行被批注（`annotated` 且带 `wiki_id`）→ `doc.annotated`。
///
/// 为什么要分开：任务提及与文档提及**共用 `mentioned` 这个 kind**
/// （见 `notify_doc_mentioned`），只能靠 `wiki_id` 区分。而 webhook 收不到文档事件，
/// 所以 `doc.mentioned` / `doc.annotated` **不进** `webhooks::ALLOWED_EVENTS`，只在这里生效。
pub fn notification_event_type(kind: &str, wiki_id: Option<Uuid>) -> Option<&'static str> {
    if wiki_id.is_some() {
        if kind == KIND_MENTIONED {
            return Some("doc.mentioned");
        }
        if kind == KIND_ANNOTATED {
            return Some("doc.annotated");
        }
    }
    notification_kind_to_event(kind)
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, query: &ListNotificationsQuery) -> Result<NotificationListResponse, NotificationError> {
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(30).clamp(1, 100);
    let unread_only = query.unread_only.unwrap_or(false);
    let base = || {
        let mut statement = notifications::Entity::find().filter(notifications::Column::UserId.eq(current_user.user_id));
        if unread_only {
            statement = statement.filter(notifications::Column::ReadAt.is_null());
        }
        if query.actionable_only.unwrap_or(false) {
            statement = statement.filter(actionable_condition());
        }
        statement
    };
    let total = base().count(db).await?;
    let items = base()
        .order_by_desc(notifications::Column::CreatedAt)
        .order_by_desc(notifications::Column::Id)
        .offset((page - 1) * page_size)
        .limit(page_size)
        .all(db)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    let unread_count = unread_count(db, current_user).await?;
    Ok(NotificationListResponse {
        items,
        page,
        page_size,
        total,
        unread_count,
    })
}

pub async fn unread_count(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<u64, NotificationError> {
    Ok(notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(current_user.user_id))
        .filter(notifications::Column::ReadAt.is_null())
        .count(db)
        .await?)
}

pub async fn mark_read(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<(), NotificationError> {
    let model = notifications::Entity::find_by_id(id)
        .filter(notifications::Column::UserId.eq(current_user.user_id))
        .one(db)
        .await?
        .ok_or(NotificationError::NotFound)?;
    if model.read_at.is_some() {
        return Ok(());
    }
    let mut active: notifications::ActiveModel = model.into();
    active.read_at = Set(Some(Utc::now()));
    active.update(db).await?;
    Ok(())
}

pub async fn mark_all_read(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<u64, NotificationError> {
    let unread = notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(current_user.user_id))
        .filter(notifications::Column::ReadAt.is_null())
        .all(db)
        .await?;
    let now = Utc::now();
    let mut updated = 0;
    for model in unread {
        let mut active: notifications::ActiveModel = model.into();
        active.read_at = Set(Some(now));
        active.update(db).await?;
        updated += 1;
    }
    Ok(updated)
}

impl From<notifications::Model> for NotificationView {
    fn from(value: notifications::Model) -> Self {
        Self {
            id: value.id,
            r#type: value.r#type,
            actor_name: value.actor_name,
            summary: value.summary,
            task_key: value.task_key,
            project_key: value.project_key,
            wiki_id: value.wiki_id,
            log_id: value.log_id,
            risk_level: value.risk_level,
            recipient_role: value.recipient_role,
            read_at: value.read_at,
            created_at: value.created_at,
        }
    }
}

/// 「这条通知进不进可执行事件集」—— **「该不该动手」的唯一出口**。
///
/// 从 `agent_channel::service` 下沉到这里：无人值守运行器（`/api/v1/agent/events`）
/// 和给人看的「需要处理」列表（`/api/v1/notifications?actionable_only=true`）
/// **必须用同一个判据**，否则运行器会拉起一些界面上根本不显示、或反过来的事件。
///
/// 放行集合（逐个列出，别写成宽口径）：
/// - `mentioned` ⇒ 有人点名找我（任务里 @ / 文档里 @），无条件可执行；
/// - `annotated` ⇒ 文档里**我写的行被批注** = 点名叫我来改（接收人 = 行作者），
///   与 @提及 同级。只放「创建批注」（`recipient_role` 恒为 NULL）；
///   「批注被解决 → 回告批注作者」也是这个 kind，但落库时 role = `reporter`
///   （`ROLE_ANNOTATION_AUTHOR`），是「通知你一声」，不进 —— 按 role 区分二者。
/// - `assigned` / `review_requested` / `status_changed` / `unblocked` / `parent_ready`
///   ⇒ 明确「轮到我」的任务类。
/// - `change_approval_requested` ⇒ MCP/Agent 发起的高危变更待审批（2026-10-24）。
/// 上面几类里「我仅仅是创建人」（`recipient_role = 'reporter'`）的不进 ——
/// 创建人收到的多是「通知你一声」。写成 `IS NULL OR <> 'reporter'` 而不是裸
/// `<> 'reporter'`：SQL 里 `NULL <> 'reporter'` 是 NULL，会把角色为空的行一起丢掉。
pub(crate) fn actionable_condition() -> Condition {
    let mentioned = notifications::Column::Type.eq(KIND_MENTIONED);
    let not_reporter_role = Condition::any()
        .add(notifications::Column::RecipientRole.is_null())
        .add(notifications::Column::RecipientRole.ne(ROLE_REPORTER));
    let annotated = Condition::all().add(notifications::Column::Type.eq(KIND_ANNOTATED)).add(not_reporter_role.clone());
    let my_turn = Condition::any()
        .add(notifications::Column::Type.eq(KIND_ASSIGNED))
        .add(notifications::Column::Type.eq(KIND_REVIEW_REQUESTED))
        .add(notifications::Column::Type.eq(KIND_STATUS_CHANGED))
        .add(notifications::Column::Type.eq(KIND_UNBLOCKED))
        // 反向：前置回退 ⇒ 下游的产出依据变了，重新轮到它核对。与 `unblocked` 对称，
        // 漏了这条时通知只落站内、agent 永远不会被叫起来（2026-11-14 补）。
        .add(notifications::Column::Type.eq(KIND_REBLOCKED))
        // 子任务全部完成 → 主任务负责人该去填交接单、推进评审（接收人 = assignee）。
        .add(notifications::Column::Type.eq(KIND_PARENT_READY))
        // MCP/Agent 高危变更待审批（收件人 = 项目负责人 + key 属主本人，见 pending_change::submit）。
        .add(notifications::Column::Type.eq(KIND_CHANGE_APPROVAL_REQUESTED));
    let not_reporter = Condition::all().add(notifications::Column::WikiId.is_null()).add(not_reporter_role);
    Condition::any().add(mentioned).add(annotated).add(Condition::all().add(my_turn).add(not_reporter))
}

/// 供通知触达范围计算使用：任务的负责人、创建人、评审人集合（去重由 notify 内部完成）。
pub fn task_audience(task: &tasks::Model) -> Vec<Uuid> {
    let mut ids = vec![task.reporter_id];
    ids.extend(task.assignee_id);
    ids.extend(task.reviewer_id);
    ids
}
