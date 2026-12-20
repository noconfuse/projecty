//! Webhook 订阅管理：CRUD + 测试推送。
//! 实际推送由 background worker 异步执行。
use chrono::{DateTime, Utc};
use projecty_entity::{projects, webhook_subscriptions};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::http::extractors::CurrentUser;

#[derive(Debug, thiserror::Error)]
pub enum WebhookError {
    #[error("Webhook 订阅不存在")]
    NotFound,
    #[error("没有操作权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

#[derive(Debug, Deserialize)]
pub struct CreateSubscriptionRequest {
    /// 投递通道：generic（缺省）/ feishu / wecom / dingtalk
    pub channel_type: Option<String>,
    /// 订阅的项目集合；空数组 = 全部项目
    pub project_ids: Option<Vec<Uuid>>,
    pub url: String,
    pub secret: Option<String>,
    pub events: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSubscriptionRequest {
    /// 订阅项目集合：None = 不变；Some([]) = 改为全部项目
    pub project_ids: Option<Vec<Uuid>>,
    /// 事件集合：None = 不变；Some 必须非空且全部合法
    pub events: Option<Vec<String>>,
    /// 加签密钥三态：None = 不变；Some("") = 清除加签；Some(v) = 轮换密钥
    pub secret: Option<String>,
    /// 启用/停用：None = 不变
    pub is_active: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct SubscriptionView {
    pub id: Uuid,
    pub channel_type: String,
    pub project_ids: Vec<Uuid>,
    pub url: String,
    pub secret_masked: bool,
    pub events: Vec<String>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub const CHANNEL_TYPES: &[&str] = &["generic", "feishu", "wecom", "dingtalk"];

/// 各 IM 平台机器人 webhook 地址的固定前缀（选错平台/粘错地址时给出明确报错，避免静默失败）
fn channel_url_hint(channel: &str) -> &'static str {
    match channel {
        "feishu" => "飞书机器人地址应以 https://open.feishu.cn/open-apis/bot/v2/hook/ 开头",
        "wecom" => "企业微信机器人地址应以 https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key= 开头",
        "dingtalk" => "钉钉机器人地址应以 https://oapi.dingtalk.com/robot/send?access_token= 开头",
        _ => "URL 必须以 http:// 或 https:// 开头",
    }
}

fn channel_url_ok(channel: &str, url: &str) -> bool {
    match channel {
        "feishu" => url.starts_with("https://open.feishu.cn/open-apis/bot/v2/hook/") || url.starts_with("https://open.larksuite.com/open-apis/bot/v2/hook/"),
        "wecom" => url.starts_with("https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key="),
        "dingtalk" => url.starts_with("https://oapi.dingtalk.com/robot/send?access_token="),
        _ => url.starts_with("https://") || url.starts_with("http://"),
    }
}

const ALLOWED_EVENTS: &[&str] = &[
    "task.created",
    "task.status_changed",
    "task.commented",
    "task.assigned",
    "task.review_requested",
    "task.mentioned",
    "task.deleted",
    "task.unblocked",
    "task.reblocked",
    "task.parent_ready",
    "alert.raised",
];

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, req: CreateSubscriptionRequest) -> Result<SubscriptionView, WebhookError> {
    // 通道校验
    let channel = req.channel_type.as_deref().unwrap_or("generic");
    if !CHANNEL_TYPES.contains(&channel) {
        return Err(WebhookError::InvalidInput(format!("不支持的通道类型: {channel}")));
    }
    // URL 基础校验 + 平台地址前缀校验
    let url = req.url.trim();
    if url.is_empty() || url.len() > 500 {
        return Err(WebhookError::InvalidInput("URL 不能为空且不超过 500 字符".to_owned()));
    }
    if !channel_url_ok(channel, url) {
        return Err(WebhookError::InvalidInput(channel_url_hint(channel).to_owned()));
    }
    // 企业微信机器人没有加签机制（key 即在 URL 里），忽略传入的 secret
    let secret = if channel == "wecom" { None } else { req.secret.clone() };

    // 订阅项目集合：空数组 = 全部项目；指定的项目逐个要求存在且当前用户是成员
    let project_ids = req.project_ids.clone().unwrap_or_default();
    for pid in &project_ids {
        let project = projects::Entity::find_by_id(*pid)
            .filter(projects::Column::DeletedAt.is_null())
            .one(db)
            .await?
            .ok_or(WebhookError::NotFound)?;
        if !is_project_member(db, current_user, project.id).await? {
            return Err(WebhookError::Forbidden);
        }
    }
    // 校验事件类型
    if req.events.is_empty() {
        return Err(WebhookError::InvalidInput("至少订阅一个事件类型".to_owned()));
    }
    for e in &req.events {
        if !ALLOWED_EVENTS.contains(&e.as_str()) {
            return Err(WebhookError::InvalidInput(format!("不支持的事件类型: {e}")));
        }
    }

    let now = Utc::now();
    let subscription = webhook_subscriptions::ActiveModel {
        id: Set(Uuid::now_v7()),
        channel_type: Set(channel.to_owned()),
        project_ids: Set(Value::Array(project_ids.iter().map(|id| Value::String(id.to_string())).collect())),
        user_id: Set(current_user.user_id),
        url: Set(url.to_owned()),
        secret: Set(secret),
        events: Set(Value::Array(req.events.iter().map(|s| Value::String(s.clone())).collect())),
        is_active: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(db)
    .await?;

    // 写操作日志（不写事务，因为只是元数据）
    let _ = crate::modules::audit::writer::insert(
        db,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "webhook",
            action: "webhook_created".to_owned(),
            project_id: project_ids.first().copied(),
            task_id: None,
            target_type: "webhook_subscription".to_owned(),
            target_id: Some(subscription.id),
            summary: format!("创建 Webhook 订阅: {}", mask_url(url)),
            diff: Some(serde_json::json!({"events": req.events, "project_ids": project_ids, "channel_type": channel})),
            snapshot: None,
            output_snapshot: serde_json::to_value(build_view(&subscription)).ok(),
            result: None,
        },
    )
    .await;

    Ok(build_view(&subscription))
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<Vec<SubscriptionView>, WebhookError> {
    let rows = webhook_subscriptions::Entity::find()
        .filter(webhook_subscriptions::Column::UserId.eq(current_user.user_id))
        .filter(webhook_subscriptions::Column::DeletedAt.is_null())
        .order_by_desc(webhook_subscriptions::Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows.iter().map(build_view).collect())
}

pub async fn get(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<SubscriptionView, WebhookError> {
    let row = webhook_subscriptions::Entity::find_by_id(id)
        .filter(webhook_subscriptions::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WebhookError::NotFound)?;
    if row.user_id != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(WebhookError::Forbidden);
    }
    Ok(build_view(&row))
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<(), WebhookError> {
    let row = webhook_subscriptions::Entity::find_by_id(id)
        .filter(webhook_subscriptions::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WebhookError::NotFound)?;
    if row.user_id != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(WebhookError::Forbidden);
    }
    let now = Utc::now();
    let mut active: webhook_subscriptions::ActiveModel = row.clone().into();
    active.is_active = Set(false);
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.updated_at = Set(now);
    active.update(db).await?;

    let _ = crate::modules::audit::writer::insert(
        db,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "webhook",
            action: "webhook_deleted".to_owned(),
            project_id: project_ids_of(&row).first().copied(),
            task_id: None,
            target_type: "webhook_subscription".to_owned(),
            target_id: Some(row.id),
            summary: "删除 Webhook 订阅".to_owned(),
            diff: None,
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await;

    Ok(())
}

/// 更新订阅：URL 与 channel_type **不可改**（换地址 = 新建订阅，
/// 保证「创建告警」覆盖所有外推通道、无绕过路径）。
/// secret 三态：None = 不变；Some("") = 清除加签；Some(v) = 轮换密钥。
pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, req: UpdateSubscriptionRequest) -> Result<SubscriptionView, WebhookError> {
    let row = webhook_subscriptions::Entity::find_by_id(id)
        .filter(webhook_subscriptions::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WebhookError::NotFound)?;
    if row.user_id != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(WebhookError::Forbidden);
    }

    let mut active: webhook_subscriptions::ActiveModel = row.clone().into();
    let mut changed: Vec<&str> = Vec::new();
    let mut diff = serde_json::Map::new();

    if let Some(project_ids) = &req.project_ids {
        for pid in project_ids {
            let project = projects::Entity::find_by_id(*pid)
                .filter(projects::Column::DeletedAt.is_null())
                .one(db)
                .await?
                .ok_or(WebhookError::NotFound)?;
            if !is_project_member(db, current_user, project.id).await? {
                return Err(WebhookError::Forbidden);
            }
        }
        active.project_ids = Set(Value::Array(project_ids.iter().map(|id| Value::String(id.to_string())).collect()));
        changed.push("project_ids");
        diff.insert("project_ids".to_owned(), serde_json::json!(project_ids));
    }
    if let Some(events) = &req.events {
        if events.is_empty() {
            return Err(WebhookError::InvalidInput("至少订阅一个事件类型".to_owned()));
        }
        for e in events {
            if !ALLOWED_EVENTS.contains(&e.as_str()) {
                return Err(WebhookError::InvalidInput(format!("不支持的事件类型: {e}")));
            }
        }
        active.events = Set(Value::Array(events.iter().map(|s| Value::String(s.clone())).collect()));
        changed.push("events");
        diff.insert("events".to_owned(), serde_json::json!(events));
    }
    // 企业微信没有加签机制，忽略 secret 变更
    if row.channel_type != "wecom" {
        if let Some(secret) = &req.secret {
            if secret.is_empty() {
                active.secret = Set(None);
                diff.insert("secret".to_owned(), Value::String("cleared".to_owned()));
            } else {
                active.secret = Set(Some(secret.clone()));
                diff.insert("secret".to_owned(), Value::String("rotated".to_owned()));
            }
            changed.push("secret");
        }
    }
    if let Some(is_active) = req.is_active {
        active.is_active = Set(is_active);
        changed.push("is_active");
        diff.insert("is_active".to_owned(), serde_json::json!(is_active));
    }

    active.updated_at = Set(Utc::now());
    let updated = active.update(db).await?;

    if !changed.is_empty() {
        diff.insert("changed".to_owned(), serde_json::json!(changed));
        let _ = crate::modules::audit::writer::insert(
            db,
            current_user,
            crate::modules::audit::writer::AuditLogParams {
                module: "webhook",
                action: "webhook_updated".to_owned(),
                project_id: project_ids_of(&updated).first().copied(),
                task_id: None,
                target_type: "webhook_subscription".to_owned(),
                target_id: Some(updated.id),
                summary: "更新 Webhook 订阅".to_owned(),
                diff: Some(Value::Object(diff)),
                snapshot: None,
                output_snapshot: serde_json::to_value(build_view(&updated)).ok(),
                result: None,
            },
        )
        .await;
    }

    Ok(build_view(&updated))
}

/// 触发一次测试推送。由 handlers 调用 worker 实现。
pub async fn fire_test(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<(), WebhookError> {
    let sub = webhook_subscriptions::Entity::find_by_id(id)
        .filter(webhook_subscriptions::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WebhookError::NotFound)?;
    if sub.user_id != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(WebhookError::Forbidden);
    }
    let payload = serde_json::json!({
        "event_type": "test.ping",
        "project_key": null,
        "task_key": null,
        "actor": current_user.user_id.to_string(),
        "summary": "Webhook 测试推送",
        "created_at": Utc::now().to_rfc3339(),
        "test": true,
    });
    crate::modules::webhooks::worker::enqueue_delivery(db, &sub, "test.ping", payload).await?;
    Ok(())
}

// ---- helpers ----

/// Webhook URL 脱敏：凭证段只留头尾各 4 字符（≤8 字符全 `****`）。
/// 覆盖：飞书路径 `/hook/<token>`、企微 `?key=`、钉钉 `?access_token=`、
/// generic 常见敏感 query（key/token/access_token/sign/secret）。
/// 用于一切对外展示面（接口返回、审计摘要/快照、worker 错误链），防止机器人凭证明文外泄。
pub fn mask_url(url: &str) -> String {
    fn mask_val(v: &str) -> String {
        let n = v.chars().count();
        if n <= 8 {
            return "****".to_owned();
        }
        let head: String = v.chars().take(4).collect();
        let tail: String = v.chars().skip(n - 4).collect();
        format!("{head}****{tail}")
    }
    const SENSITIVE_KEYS: &[&str] = &["key", "access_token", "token", "sign", "secret"];
    let (base, query) = url.split_once('?').map_or((url, None), |(b, q)| (b, Some(q)));
    let base_masked = match base.split_once("/hook/") {
        Some((prefix, token)) if !token.is_empty() => format!("{prefix}/hook/{}", mask_val(token)),
        _ => base.to_owned(),
    };
    match query {
        Some(q) => {
            let masked: Vec<String> = q
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((k, v)) if SENSITIVE_KEYS.contains(&k) && !v.is_empty() => format!("{k}={}", mask_val(v)),
                    _ => pair.to_owned(),
                })
                .collect();
            format!("{base_masked}?{}", masked.join("&"))
        }
        None => base_masked,
    }
}

/// 解析订阅的项目集合（JSON 字符串数组 → Vec<Uuid>，非法项静默丢弃）
pub fn project_ids_of(m: &webhook_subscriptions::Model) -> Vec<Uuid> {
    match &m.project_ids {
        Value::Array(arr) => arr.iter().filter_map(|v| v.as_str()).filter_map(|s| Uuid::parse_str(s).ok()).collect(),
        _ => Vec::new(),
    }
}

fn build_view(m: &webhook_subscriptions::Model) -> SubscriptionView {
    let events: Vec<String> = match &m.events {
        Value::Array(arr) => arr.iter().filter_map(|v| v.as_str().map(|s| s.to_owned())).collect(),
        _ => Vec::new(),
    };
    SubscriptionView {
        id: m.id,
        channel_type: m.channel_type.clone(),
        project_ids: project_ids_of(m),
        url: mask_url(&m.url),
        secret_masked: m.secret.is_some(),
        events,
        is_active: m.is_active,
        created_at: m.created_at,
        updated_at: m.updated_at,
    }
}

async fn is_project_member(db: &DatabaseConnection, u: &CurrentUser, pid: Uuid) -> Result<bool, WebhookError> {
    if u.system_role.is_super_admin() {
        return Ok(true);
    }
    let member = projecty_entity::project_members::Entity::find()
        .filter(projecty_entity::project_members::Column::ProjectId.eq(pid))
        .filter(projecty_entity::project_members::Column::UserId.eq(u.user_id))
        .filter(projecty_entity::project_members::Column::RevokedAt.is_null())
        .one(db)
        .await?;
    Ok(member.is_some())
}

/// 判断订阅是否匹配某个事件（激活状态 + 事件类型）。项目归属匹配见 `matches_project`。
pub fn matches_event(sub: &webhook_subscriptions::Model, event_type: &str) -> bool {
    if !sub.is_active || sub.deleted_at.is_some() {
        return false;
    }
    let events: Vec<&str> = match &sub.events {
        Value::Array(arr) => arr.iter().filter_map(|v| v.as_str()).collect(),
        _ => return false,
    };
    events.contains(&event_type)
}

/// 判断订阅是否覆盖某个项目：空集合 = 全部项目；
/// `project_id=None`（项目已删的平台级事件）只命中空集合订阅。
pub fn matches_project(sub: &webhook_subscriptions::Model, project_id: Option<Uuid>) -> bool {
    let ids = project_ids_of(sub);
    if ids.is_empty() {
        return true;
    }
    match project_id {
        Some(pid) => ids.contains(&pid),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::mask_url;

    #[test]
    fn masks_feishu_hook_token() {
        let url = "https://open.feishu.cn/open-apis/bot/v2/hook/a1b2c3d4-e5f6-7890-abcd-ef1234567890";
        assert_eq!(mask_url(url), "https://open.feishu.cn/open-apis/bot/v2/hook/a1b2****7890");
    }

    #[test]
    fn masks_wecom_key() {
        let url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=693axxx-yyy-zzz";
        assert_eq!(mask_url(url), "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=693a****-zzz");
    }

    #[test]
    fn masks_dingtalk_access_token() {
        let url = "https://oapi.dingtalk.com/robot/send?access_token=abcdef1234567890token";
        assert_eq!(mask_url(url), "https://oapi.dingtalk.com/robot/send?access_token=abcd****oken");
    }

    #[test]
    fn masks_generic_sensitive_query_but_keeps_others() {
        let url = "https://example.com/hook?token=short&foo=bar&secret=verylongsecretvalue";
        assert_eq!(mask_url(url), "https://example.com/hook?token=****&foo=bar&secret=very****alue");
    }

    #[test]
    fn leaves_plain_url_untouched() {
        let url = "https://example.com/webhook/receive";
        assert_eq!(mask_url(url), url);
    }
}
