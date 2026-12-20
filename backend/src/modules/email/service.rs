//! 邮件通知（docs/19）：邮件 = 站内通知的外发通道。
//!
//! 三个职责：
//! 1. SMTP 配置读写（`system_settings` 单例行，超管维护）
//! 2. 用户邮件偏好读写（`users.email_notify_enabled`，布尔开关，本人维护）
//! 3. 邮件投递入队（`notify()`/`notify_alert()` 复用站内通知接收人，逐人写 `email_deliveries`）
//!
//! 发送与重试在 `worker.rs`；subject/body 生成在 `template.rs`。

use chrono::{DateTime, Utc};
use projecty_entity::{email_deliveries, system_settings, users};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::http::extractors::CurrentUser;

use super::template;

#[derive(Debug, thiserror::Error)]
pub enum EmailError {
    #[error("没有操作权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

// ---------- SMTP 配置 ----------

/// 可接受的 SMTP 配置 JSON（`system_settings.smtp_config`）。
/// serde rename 后与前端字段一致；password 只写不回读。
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SmtpConfig {
    pub host: String,
    /// 默认 587（TLS 用 STARTTLS）；明文模式任意端口。
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from: String,
    pub from_name: Option<String>,
    /// true = STARTTLS（默认 587）；false = 明文（内网谨慎启用）。
    pub tls: Option<bool>,
}

/// 返回给前端的 SMTP 配置视图。
/// 该接口仅超管可访问；password 明文直接返回，供前端「显示密码」能力使用。
#[derive(Debug, Serialize)]
pub struct SmtpConfigView {
    pub enabled: bool,
    pub host: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from: String,
    pub from_name: Option<String>,
    pub tls: bool,
    pub has_password: bool,
}

/// 从 system_settings 读 SMTP 配置；未配置时返回默认（host 空、未启用）。
pub async fn read_smtp(db: &DatabaseConnection) -> Result<SmtpConfigV2, EmailError> {
    let row = system_settings::Entity::find_by_id("singleton").one(db).await?;
    Ok(SmtpConfigV2 {
        enabled: row.as_ref().map(|r| r.smtp_enabled).unwrap_or(false),
        config: row
            .and_then(|r| r.smtp_config)
            .and_then(|v| serde_json::from_value::<SmtpConfig>(v).ok())
            .unwrap_or_else(default_config),
    })
}

pub fn default_config() -> SmtpConfig {
    SmtpConfig {
        host: String::new(),
        port: Some(587),
        username: None,
        password: None,
        from: String::new(),
        from_name: None,
        tls: Some(true),
    }
}

/// SMTP 配置视图（供管理员查看）。
pub fn smtp_view(cfg: &SmtpConfigV2) -> SmtpConfigView {
    SmtpConfigView {
        enabled: cfg.enabled,
        host: cfg.config.host.clone(),
        port: cfg.config.port,
        username: cfg.config.username.clone(),
        password: cfg.config.password.clone(),
        from: cfg.config.from.clone(),
        from_name: cfg.config.from_name.clone(),
        tls: cfg.config.tls.unwrap_or(true),
        has_password: cfg.config.password.is_some(),
    }
}

/// 读 SMTP 配置：内部使用（worker 用）。
#[derive(Debug, Clone)]
pub struct SmtpConfigV2 {
    pub enabled: bool,
    pub config: SmtpConfig,
}

/// 写 SMTP 配置：password 传 None 或空表示保留原值；传 "••••" 等掩码也保留原值。
pub async fn update_smtp(db: &DatabaseConnection, current_user: &CurrentUser, input: SmtpConfigInput) -> Result<SmtpConfigView, EmailError> {
    if !current_user.system_role.is_super_admin() {
        return Err(EmailError::Forbidden);
    }
    let existing = read_smtp(db).await?.config;
    let enabled = input.enabled;
    let host = input.host.trim().to_owned();
    if host.is_empty() && enabled {
        return Err(EmailError::InvalidInput("SMTP 主机不能为空".to_owned()));
    }
    let from = input.from.trim().to_owned();
    if from.is_empty() && enabled {
        return Err(EmailError::InvalidInput("发件人地址不能为空".to_owned()));
    }
    let password = match input.password.as_deref() {
        // 空/掩码 → 保留原密码；否则覆盖
        None | Some("") | Some("••••••") => existing.password.clone(),
        Some(p) => Some(p.to_owned()),
    };
    let config = SmtpConfig {
        host,
        port: input.port.or(existing.port).or(Some(587)),
        username: input.username.or(existing.username),
        password,
        from,
        from_name: input.from_name.or(existing.from_name),
        tls: input.tls.or(existing.tls).or(Some(true)),
    };

    let now = Utc::now();
    match system_settings::Entity::find_by_id("singleton").one(db).await? {
        Some(m) => {
            let mut am: system_settings::ActiveModel = m.into();
            am.smtp_enabled = Set(enabled);
            am.smtp_config = Set(Some(serde_json::to_value(&config).map_err(|e| EmailError::InvalidInput(e.to_string()))?));
            am.updated_at = Set(now);
            am.update(db).await?;
        }
        None => {
            system_settings::ActiveModel {
                id: Set("singleton".to_owned()),
                kill_switch_active: Set(false),
                kill_switch_reason: Set(None),
                kill_switch_by: Set(None),
                kill_switch_at: Set(None),
                smtp_enabled: Set(enabled),
                smtp_config: Set(Some(serde_json::to_value(&config).map_err(|e| EmailError::InvalidInput(e.to_string()))?)),
                updated_at: Set(now),
            }
            .insert(db)
            .await?;
        }
    }

    crate::modules::audit::writer::insert(
        db,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "system",
            action: "smtp_config_updated".to_owned(),
            project_id: None,
            task_id: None,
            target_type: "system_settings".to_owned(),
            target_id: None,
            summary: if enabled {
                "更新 SMTP 配置（已启用）".to_owned()
            } else {
                "更新 SMTP 配置（已停用）".to_owned()
            },
            diff: Some(json!({ "enabled": enabled, "host": config.host })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;

    Ok(smtp_view(&SmtpConfigV2 { enabled, config }))
}

#[derive(Debug, Deserialize)]
pub struct SmtpConfigInput {
    pub enabled: bool,
    pub host: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    /** 传空/掩码 = 保留原密码 */
    pub password: Option<String>,
    pub from: String,
    pub from_name: Option<String>,
    pub tls: Option<bool>,
}

// ---------- 用户邮件偏好 ----------

#[derive(Debug, Serialize)]
pub struct NotificationSettingsView {
    pub email: Option<String>,
    /// 是否接收邮件通知（范围与站内通知一致，单一开关）
    pub email_notify_enabled: bool,
    /// 是否有可用的 SMTP（前端提示"管理员尚未配置邮件服务"用）
    pub smtp_configured: bool,
}

pub async fn get_my_settings(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<NotificationSettingsView, EmailError> {
    let smtp = read_smtp(db).await?;
    let user = users::Entity::find_by_id(current_user.user_id).one(db).await?.ok_or(EmailError::Forbidden)?;
    Ok(NotificationSettingsView {
        email: user.email,
        email_notify_enabled: user.email_notify_enabled,
        smtp_configured: smtp.enabled && !smtp.config.host.is_empty(),
    })
}

pub async fn update_my_settings(db: &DatabaseConnection, current_user: &CurrentUser, enabled: bool) -> Result<NotificationSettingsView, EmailError> {
    let user = users::Entity::find_by_id(current_user.user_id).one(db).await?.ok_or(EmailError::Forbidden)?;
    // 要开启就必须有邮箱（范围与站内通知一致，用户不选类型）
    if enabled && user.email.as_deref().map_or(true, |e| e.trim().is_empty()) {
        return Err(EmailError::InvalidInput("请先在个人资料中填写邮箱".to_owned()));
    }
    let mut am: users::ActiveModel = user.into();
    am.email_notify_enabled = Set(enabled);
    am.updated_at = Set(Utc::now());
    am.update(db).await?;
    crate::modules::audit::writer::insert(
        db,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "users",
            action: "notification_settings_updated".to_owned(),
            project_id: None,
            task_id: None,
            target_type: "user".to_owned(),
            target_id: Some(current_user.user_id),
            summary: if enabled { "开启邮件通知".to_owned() } else { "关闭邮件通知".to_owned() },
            diff: Some(json!({ "email_notify_enabled": enabled })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    get_my_settings(db, current_user).await
}

// ---------- 事件白名单 ----------
//
// ⚠️ 值必须与 `notifications::service::KIND_*` 逐字一致（同一套字符串在两边各存一份常量）。
// 加新通知 kind 时**必须同步在这里加**，否则邮件落到 `title_of` 的通用兜底（`[朴捷] 通知：…`）。

// 任务类（有 task_key）
pub const KIND_CREATED: &str = "created";
pub const KIND_ASSIGNED: &str = "assigned";
pub const KIND_REVIEW_REQUESTED: &str = "review_requested";
pub const KIND_COMMENTED: &str = "commented";
pub const KIND_STATUS_CHANGED: &str = "status_changed";
pub const KIND_MENTIONED: &str = "mentioned";
pub const KIND_DELETED: &str = "deleted";
/// 任务被恢复（与 `notifications::service::KIND_RESTORED` 同值）。
pub const KIND_RESTORED: &str = "restored";
/// 前置任务全清、后置任务可以开工（与 `notifications::service::KIND_UNBLOCKED` 同值）。
pub const KIND_UNBLOCKED: &str = "unblocked";
/// 前置任务回退、下游产出依据可能变化（与 `notifications::service::KIND_REBLOCKED` 同值）。
pub const KIND_REBLOCKED: &str = "reblocked";
/// 主任务子任务全部完成，提醒负责人填交接单、推进评审（与 `notifications::service::KIND_PARENT_READY` 同值）。
pub const KIND_PARENT_READY: &str = "parent_ready";
/// 任务被改：字段变更 / 改派（与 `notifications::service::KIND_UPDATED` 同值）。
pub const KIND_UPDATED: &str = "updated";
/// 任务被顺延到下一个周期（与 `notifications::service::KIND_DEFERRED` 同值）。
pub const KIND_DEFERRED: &str = "deferred";

// 非任务类（无 task_key）
pub const KIND_RISK_ALERT: &str = "risk_alert";
pub const KIND_DOC_CHANGED: &str = "doc_changed";
/// 文档正文里 @我。站内复用 `mentioned`，邮件这边单独一个 kind 才能给出「文档提到了你」的标题。
pub const KIND_DOC_MENTIONED: &str = "doc_mentioned";
/// 文档里的行被批注（站内用 `annotated`）。邮件单独一个 kind 才能给出批注专属标题；
/// 「批注被解决」回告只发站内，不走这里。
pub const KIND_DOC_ANNOTATED: &str = "doc_annotated";
pub const KIND_PERIOD_STARTED: &str = "period_started";
pub const KIND_PERIOD_CLOSED: &str = "period_closed";
pub const KIND_PERIOD_CLOSE_SUGGESTED: &str = "period_close_suggested";
pub const KIND_MILESTONE_REACHED: &str = "milestone_reached";
pub const KIND_MILESTONE_DUE: &str = "milestone_due";
/// 被加入项目（与 `notifications::service::KIND_PROJECT_ADDED` 同值）。
pub const KIND_PROJECT_ADDED: &str = "project_added";
/// L2 高危变更待审批（与 `notifications::service::KIND_CHANGE_APPROVAL_REQUESTED` 同值）。
pub const KIND_CHANGE_APPROVAL_REQUESTED: &str = "change_approval_requested";
/// L2 高危变更被批准（与 `notifications::service::KIND_CHANGE_APPROVED` 同值）。
pub const KIND_CHANGE_APPROVED: &str = "change_approved";
/// L2 高危变更被拒绝（与 `notifications::service::KIND_CHANGE_REJECTED` 同值）。
pub const KIND_CHANGE_REJECTED: &str = "change_rejected";

// ---------- 入队（唯一出口） ----------

/// SMTP 总开关是否可用（未开 / 没配 host 就不必入队）。
async fn smtp_ready<C: ConnectionTrait + Send + Sync>(conn: &C) -> Result<bool, sea_orm::DbErr> {
    let (enabled, cfg) = read_smtp_conn(conn).await?;
    Ok(enabled && !cfg.host.trim().is_empty())
}

/// 从一批站内通知接收人里筛出「开了邮件通知 + 邮箱非空」的人（按 id 去重）。
async fn email_recipients<C: ConnectionTrait + Send + Sync>(conn: &C, recipient_ids: &[Uuid]) -> Result<Vec<(Uuid, String)>, sea_orm::DbErr> {
    let rows = users::Entity::find()
        .filter(users::Column::Id.is_in(recipient_ids.to_vec()))
        .filter(users::Column::DeletedAt.is_null())
        .all(conn)
        .await?;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for u in rows {
        if !seen.insert(u.id) {
            continue;
        }
        let email = u.email.as_deref().map(|e| e.trim()).unwrap_or("");
        if !u.email_notify_enabled || email.is_empty() {
            continue;
        }
        out.push((u.id, email.to_owned()));
    }
    Ok(out)
}

/// **邮件入队的唯一出口**（docs/19：邮件 = 站内通知的外发通道，范围与站内通知完全一致）。
///
/// 所有 `notify*` 函数写完站内通知后都调这里，对同一批接收人逐人写一条 `email_deliveries`。
/// 三个可选上下文决定邮件里的深链（互斥优先）：
/// - `task_key` 有值 → 链接指向任务页；
/// - 否则 `wiki_id` 有值 → 指向文档页；
/// - 否则只有 `project_key` → 指向项目页。
///
/// ⚠️ 调用方必须 `let _ =` 吞掉返回值：邮件是旁路，不能拖垮站内通知 / webhook。
#[allow(clippy::too_many_arguments)]
pub async fn enqueue_email<C>(
    conn: &C,
    recipient_ids: &[Uuid],
    event_kind: &str,
    project_key: Option<&str>,
    task_key: Option<&str>,
    wiki_id: Option<Uuid>,
    summary: &str,
    now: DateTime<Utc>,
) -> Result<(), sea_orm::DbErr>
where
    C: ConnectionTrait + Send + Sync,
{
    if !smtp_ready(conn).await? {
        return Ok(());
    }
    for (user_id, email) in email_recipients(conn, recipient_ids).await? {
        email_deliveries::ActiveModel {
            id: Set(Uuid::now_v7()),
            user_id: Set(user_id),
            notification_id: Set(None),
            event_type: Set(event_kind.to_owned()),
            project_key: Set(project_key.map(|s| s.to_owned())),
            task_key: Set(task_key.map(|s| s.to_owned())),
            wiki_id: Set(wiki_id),
            summary: Set(summary.chars().take(500).collect()),
            subject: Set(template::subject_of(event_kind, task_key, summary)),
            to_email: Set(email),
            status: Set("pending".to_owned()),
            attempts: Set(0),
            next_retry_at: Set(None),
            sent_at: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(conn)
        .await?;
    }
    Ok(())
}

/// 从任意连接读 SMTP 总开关 + 配置（内部用；online read_smtp 只吃 DatabaseConnection）。
async fn read_smtp_conn<C: ConnectionTrait + Send + Sync>(conn: &C) -> Result<(bool, SmtpConfig), sea_orm::DbErr> {
    let row = system_settings::Entity::find_by_id("singleton").one(conn).await?;
    let enabled = row.as_ref().map(|r| r.smtp_enabled).unwrap_or(false);
    let cfg = row
        .and_then(|r| r.smtp_config)
        .and_then(|v| serde_json::from_value::<SmtpConfig>(v).ok())
        .unwrap_or_else(default_config);
    Ok((enabled, cfg))
}
