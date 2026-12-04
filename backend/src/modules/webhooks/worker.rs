//! Webhook 异步推送 worker。
//! 在 main.rs 启动时 spawn，每 10 秒轮询 pending deliveries 并 HTTP POST。
//! 失败按指数退避重试，最多 5 次。
//!
//! 渠道适配（channel_type）：
//! - generic：原样 JSON + `X-Webhook-Signature` 签名头（SHA256(secret+body)，向后兼容）
//! - feishu/wecom/dingtalk：转换为平台文本消息格式，按平台规则加签
//! - 成功判定：HTTP 2xx 之外，IM 渠道还要看响应体业务错误码（三家出错时 HTTP 也是 200）
//! - 项目匹配在内存侧完成（matches_project）：订阅表量小，全量拉取无压力
use std::collections::HashMap;

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chrono::{Duration, Utc};
use hmac::{Hmac, KeyInit, Mac};
use projecty_entity::{projects, webhook_deliveries, webhook_subscriptions};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, ExprTrait, QueryFilter, QuerySelect, Set};
use serde_json::{Value, json};
use sha2::Sha256;
use uuid::Uuid;

const MAX_ATTEMPTS: i32 = 5;
const POLL_INTERVAL_SECS: u64 = 10;
const HTTP_TIMEOUT_SECS: u64 = 10;
/// 落库的响应体截断长度（IM 平台错误详情留档排查用）
const BODY_KEEP_MAX: usize = 500;

pub async fn run(db: DatabaseConnection) {
    tracing::info!("webhook worker started, poll interval = {POLL_INTERVAL_SECS}s");
    let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(HTTP_TIMEOUT_SECS)).build() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(?e, "failed to build reqwest client, webhook worker disabled");
            return;
        }
    };

    let mut interval = tokio::time::interval(std::time::Duration::from_secs(POLL_INTERVAL_SECS));
    loop {
        interval.tick().await;
        match process_batch(&db, &client).await {
            Ok(n) if n > 0 => tracing::debug!(processed = n, "webhook worker batch"),
            Err(e) => tracing::error!(?e, "webhook worker batch error"),
            _ => {}
        }
    }
}

async fn process_batch(db: &DatabaseConnection, client: &reqwest::Client) -> Result<u64, sea_orm::DbErr> {
    let now = Utc::now();
    // 取 status=pending 且已到重试时间的
    let deliveries = webhook_deliveries::Entity::find()
        .filter(webhook_deliveries::Column::Status.is_in(vec!["pending".to_owned(), "retry".to_owned()]))
        .filter(webhook_deliveries::Column::NextRetryAt.is_null().or(webhook_deliveries::Column::NextRetryAt.lte(now)))
        .limit(50)
        .all(db)
        .await?;

    if deliveries.is_empty() {
        return Ok(0);
    }
    // 批量预取订阅(每批至多 50 条 delivery),避免循环内 per-delivery 一次查询。
    let sub_ids: Vec<Uuid> = deliveries.iter().map(|d| d.subscription_id).collect();
    let subs: HashMap<Uuid, webhook_subscriptions::Model> = webhook_subscriptions::Entity::find()
        .filter(webhook_subscriptions::Column::Id.is_in(sub_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|s| (s.id, s))
        .collect();

    let mut processed = 0u64;
    for delivery in deliveries {
        // 加载对应 subscription
        let sub = match subs.get(&delivery.subscription_id) {
            Some(s) if s.is_active && s.deleted_at.is_none() => s,
            _ => {
                // 订阅已删除或停用 → 直接标记 skipped
                let mut active: webhook_deliveries::ActiveModel = delivery.clone().into();
                active.status = Set("skipped".to_owned());
                active.updated_at = Set(now);
                let _ = active.update(db).await;
                continue;
            }
        };

        match push(client, sub, &delivery.payload).await {
            Ok((code, body)) if is_success(&sub.channel_type, code, &body) => {
                let mut active: webhook_deliveries::ActiveModel = delivery.clone().into();
                active.status = Set("success".to_owned());
                active.response_code = Set(Some(code as i32));
                active.response_body = Set(Some(truncate(&body, BODY_KEEP_MAX)));
                active.delivered_at = Set(Some(now));
                active.updated_at = Set(now);
                let _ = active.update(db).await;
                processed += 1;
            }
            Ok((code, body)) => {
                // HTTP 非 2xx 或平台业务错误码非 0 → 进入重试或终态
                handle_failure(db, &delivery, code as i32, Some(truncate(&body, BODY_KEEP_MAX)), now).await;
                processed += 1;
            }
            Err(e) => {
                handle_failure(db, &delivery, 0, Some(error_chain(&e)), now).await;
                processed += 1;
            }
        }
    }
    Ok(processed)
}

async fn handle_failure(db: &DatabaseConnection, delivery: &webhook_deliveries::Model, code: i32, err_body: Option<String>, now: chrono::DateTime<Utc>) {
    tracing::warn!(
        delivery_id = %delivery.id,
        event = %delivery.event_type,
        http_code = code,
        error = err_body.as_deref().unwrap_or(""),
        "webhook push failed"
    );
    let attempts = delivery.attempts + 1;
    let mut active: webhook_deliveries::ActiveModel = delivery.clone().into();
    active.attempts = Set(attempts);
    active.response_code = Set(Some(code));
    active.response_body = Set(err_body);
    active.updated_at = Set(now);
    if attempts >= MAX_ATTEMPTS {
        active.status = Set("failed".to_owned());
        active.next_retry_at = Set(None);
    } else {
        // 指数退避: 30s, 2m, 8m, 32m ...
        let backoff_secs: i64 = 30 * 4i64.pow(attempts as u32 - 1);
        active.status = Set("retry".to_owned());
        active.next_retry_at = Set(Some(now + Duration::seconds(backoff_secs)));
    }
    let _ = active.update(db).await;
}

// ──────────────────────────── 渠道适配 ────────────────────────────

/// 构造渠道请求并发送，返回 (HTTP 状态码, 响应体)。
async fn push(client: &reqwest::Client, sub: &webhook_subscriptions::Model, payload: &Value) -> Result<(u16, String), reqwest::Error> {
    let (url, body) = match sub.channel_type.as_str() {
        "feishu" => (sub.url.clone(), build_feishu_body(sub, payload)),
        "wecom" => (sub.url.clone(), build_im_text_body(payload)),
        "dingtalk" => (dingtalk_url(sub), build_im_text_body(payload)),
        _ => (sub.url.clone(), payload.clone()),
    };

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    // generic 保留原签名头：hex(SHA256(secret + body))，向后兼容
    if sub.channel_type == "generic"
        && let Some(secret) = &sub.secret
        && let Ok(sig) = compute_signature(secret, &body)
        && let Ok(val) = HeaderValue::from_str(&sig)
    {
        headers.insert("X-Webhook-Signature", val);
    }

    let resp = client.post(&url).headers(headers).json(&body).send().await?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    Ok((status, text))
}

/// 渠道成功判定：HTTP 2xx 之外，IM 渠道还要看响应体业务错误码（飞书 code / 企微钉钉 errcode）。
fn is_success(channel_type: &str, status: u16, body: &str) -> bool {
    if !(200..=299).contains(&status) {
        return false;
    }
    match channel_type {
        "feishu" => json_code_is_zero(body, "code"),
        "wecom" | "dingtalk" => json_code_is_zero(body, "errcode"),
        _ => true,
    }
}

/// 响应体 JSON 的指定错误码字段为 0 则成功；解析失败/字段缺失时宽容视为成功（不冤枉正常推送）。
fn json_code_is_zero(body: &str, field: &str) -> bool {
    match serde_json::from_str::<Value>(body) {
        Ok(v) => v.get(field).and_then(Value::as_i64).map(|c| c == 0).unwrap_or(true),
        Err(_) => true,
    }
}

/// IM 文本：优先 summary（人话文案，含 task_key 项目前缀），缺失时退回 event_type。
fn im_text(payload: &Value) -> String {
    let text = payload
        .get("summary")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| payload.get("event_type").and_then(Value::as_str).unwrap_or("项目事件").to_owned());
    format!("【projecty】{text}")
}

/// 企微/钉钉文本消息体（两家同构）：{"msgtype":"text","text":{"content":...}}
fn build_im_text_body(payload: &Value) -> Value {
    json!({
        "msgtype": "text",
        "text": { "content": im_text(payload) },
    })
}

/// 飞书文本消息体：{"msg_type":"text","content":{"text":...}}；有 secret 时附加加签参数。
fn build_feishu_body(sub: &webhook_subscriptions::Model, payload: &Value) -> Value {
    let mut body = json!({
        "msg_type": "text",
        "content": { "text": im_text(payload) },
    });
    if let Some(secret) = sub.secret.as_deref() {
        // 飞书加签：以 "{timestamp}\n{secret}" 为 key 对空串做 HMAC-SHA256，base64
        let ts = Utc::now().timestamp().to_string();
        let sign = hmac_sha256_b64(format!("{ts}\n{secret}").as_bytes(), b"");
        body["timestamp"] = Value::String(ts);
        body["sign"] = Value::String(sign);
    }
    body
}

/// 钉钉加签后的 URL：把 timestamp/sign 拼在 query 上；无 secret 时原样返回。
fn dingtalk_url(sub: &webhook_subscriptions::Model) -> String {
    let Some(secret) = sub.secret.as_deref() else {
        return sub.url.clone();
    };
    // 钉钉加签：HMAC-SHA256(key=secret, msg="{timestamp}\n{secret}")，base64 后 URL 编码
    let ts_ms = Utc::now().timestamp_millis();
    let string_to_sign = format!("{ts_ms}\n{secret}");
    let sign = hmac_sha256_b64(secret.as_bytes(), string_to_sign.as_bytes())
        .replace('+', "%2B")
        .replace('/', "%2F")
        .replace('=', "%3D");
    format!("{}&timestamp={ts_ms}&sign={sign}", sub.url)
}

fn hmac_sha256_b64(key: &[u8], msg: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC-SHA256 接受任意长度 key");
    mac.update(msg);
    B64.encode(mac.finalize().into_bytes())
}

fn truncate(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// reqwest 顶层错误只有 "error sending request for url"，
/// 必须 walk source 链才能看到根因（DNS / TLS / 连接被拒等）。
fn error_chain(e: &reqwest::Error) -> String {
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        msg.push_str(" <- ");
        msg.push_str(&s.to_string());
        src = s.source();
    }
    // reqwest 错误文案常带完整 URL（机器人 token / key 就在里面）——落库与日志前打码
    if let Some(u) = e.url() {
        msg = msg.replace(u.as_str(), &super::service::mask_url(u.as_str()));
    }
    truncate(&msg, BODY_KEEP_MAX)
}

fn compute_signature(secret: &str, payload: &Value) -> Result<String, ()> {
    use sha2::Digest;
    let body = serde_json::to_string(payload).map_err(|_| ())?;
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hasher.update(body.as_bytes());
    Ok(crate::common::hex_encode(&hasher.finalize()))
}

// ---- 入队接口：供 notifications::notify() 和测试推送调用 ----

/// 在事务外入队。caller 保证 sub.events 包含 event_type。
pub async fn enqueue_delivery<C>(conn: &C, sub: &webhook_subscriptions::Model, event_type: &str, payload: Value) -> Result<(), sea_orm::DbErr>
where
    C: sea_orm::ConnectionTrait + Send + Sync,
{
    let now = Utc::now();
    webhook_deliveries::ActiveModel {
        id: Set(Uuid::now_v7()),
        subscription_id: Set(sub.id),
        notification_id: Set(None),
        event_type: Set(event_type.to_owned()),
        project_key: Set(payload.get("project_key").and_then(|v| v.as_str()).map(|s| s.to_owned())),
        payload: Set(payload),
        status: Set("pending".to_owned()),
        response_code: Set(None),
        response_body: Set(None),
        attempts: Set(0),
        next_retry_at: Set(None),
        delivered_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(conn)
    .await?;
    Ok(())
}

/// 平台级事件入队（docs/16 §4.4）：无项目归属的事件（如无项目归属的 A8）
/// 只投递给未限定项目的订阅。
pub async fn enqueue_deliveries_for_platform_event<C>(conn: &C, event_type: &str, payload: Value) -> Result<(), sea_orm::DbErr>
where
    C: sea_orm::ConnectionTrait + Send + Sync,
{
    let subs = webhook_subscriptions::Entity::find()
        .filter(webhook_subscriptions::Column::IsActive.eq(true))
        .filter(webhook_subscriptions::Column::DeletedAt.is_null())
        .all(conn)
        .await?;
    for sub in subs {
        if !crate::modules::webhooks::service::matches_event(&sub, event_type) || !crate::modules::webhooks::service::matches_project(&sub, None) {
            continue;
        }
        enqueue_delivery(conn, &sub, event_type, payload.clone()).await?;
    }
    Ok(())
}

/// 在事务内入队（供 notifications::notify() 调用）。
pub async fn enqueue_deliveries_for_event<C>(conn: &C, event_type: &str, project_key: &str, payload: Value) -> Result<(), sea_orm::DbErr>
where
    C: sea_orm::ConnectionTrait + Send + Sync,
{
    // project_key → project_id 一次查询;项目不存在时 project_id=None,
    // matches_project 只命中未限定项目的订阅 —— 与原「子查询为 NULL」的语义一致。
    let project_id = projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(conn)
        .await?
        .map(|p| p.id);
    // 订阅表量小，全量拉取后在内存侧做事件 + 项目双匹配
    let subs = webhook_subscriptions::Entity::find()
        .filter(webhook_subscriptions::Column::IsActive.eq(true))
        .filter(webhook_subscriptions::Column::DeletedAt.is_null())
        .all(conn)
        .await?;

    for sub in subs {
        if !crate::modules::webhooks::service::matches_event(&sub, event_type) || !crate::modules::webhooks::service::matches_project(&sub, project_id) {
            continue;
        }
        enqueue_delivery(conn, &sub, event_type, payload.clone()).await?;
    }
    Ok(())
}
