//! 邮件投递 worker（docs/19 §9）：照 webhooks/worker.rs 的轮询 + 指数退避骨架。
//! 启动时 spawn，每 30s 轮询 email_deliveries 的 pending/retry 行并 SMTP 发送。
//! 发送前检查 smtp_enabled；关闭则跳过（不标记失败，避免噪音）。

use chrono::{Duration, Utc};
use lettre::Transport;
use lettre::transport::smtp::SmtpTransport;
use projecty_entity::email_deliveries;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, ExprTrait, QueryFilter, QuerySelect, Set};

use super::service::{self, SmtpConfig};
use super::template;

const MAX_ATTEMPTS: i32 = 5;
const POLL_INTERVAL_SECS: u64 = 30;

pub async fn run(db: DatabaseConnection, web_base_url: Option<String>) {
    tracing::info!("email worker started, poll interval = {POLL_INTERVAL_SECS}s");
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(POLL_INTERVAL_SECS));
    loop {
        interval.tick().await;
        match process_batch(&db, web_base_url.as_deref()).await {
            Ok(n) if n > 0 => tracing::debug!(sent = n, "email worker batch"),
            Err(e) => tracing::error!(?e, "email worker batch error"),
            _ => {}
        }
    }
}

async fn process_batch(db: &DatabaseConnection, web_base_url: Option<&str>) -> Result<u64, sea_orm::DbErr> {
    let now = Utc::now();
    // 总开关未开 → 直接返回（不消费队列，避免噪音）；下次开启后队列仍在，可补齐发送。
    let smtp = service::read_smtp(db).await.map_err(|_| sea_orm::DbErr::Custom("read smtp".into()))?;
    if !smtp.enabled || smtp.config.host.trim().is_empty() {
        return Ok(0);
    }

    let deliveries = email_deliveries::Entity::find()
        .filter(email_deliveries::Column::Status.is_in(vec!["pending".to_owned(), "retry".to_owned()]))
        .filter(email_deliveries::Column::NextRetryAt.is_null().or(email_deliveries::Column::NextRetryAt.lte(now)))
        .limit(50)
        .all(db)
        .await?;

    let mut sent = 0u64;
    for delivery in deliveries {
        match send_one(db, &delivery, &smtp.config, web_base_url).await {
            Ok(()) => {
                let mut am: email_deliveries::ActiveModel = delivery.clone().into();
                am.status = Set("sent".to_owned());
                am.sent_at = Set(Some(now));
                am.updated_at = Set(now);
                let _ = am.update(db).await;
                sent += 1;
            }
            Err(_) => handle_failure(db, &delivery, now).await,
        }
    }
    Ok(sent)
}

async fn handle_failure(db: &DatabaseConnection, delivery: &email_deliveries::Model, now: chrono::DateTime<Utc>) {
    let attempts = delivery.attempts + 1;
    let mut am: email_deliveries::ActiveModel = delivery.clone().into();
    am.attempts = Set(attempts);
    am.updated_at = Set(now);
    if attempts >= MAX_ATTEMPTS {
        am.status = Set("failed".to_owned());
        am.next_retry_at = Set(None);
    } else {
        // 指数退避: 30s, 2m, 8m, 32m ...
        let backoff_secs: i64 = 30 * 4i64.pow(attempts as u32 - 1);
        am.status = Set("retry".to_owned());
        am.next_retry_at = Set(Some(now + Duration::seconds(backoff_secs)));
    }
    let _ = am.update(db).await;
}

async fn send_one(_db: &DatabaseConnection, delivery: &email_deliveries::Model, cfg: &SmtpConfig, web_base_url: Option<&str>) -> Result<(), anyhow::Error> {
    // 邮件链接基地址取自配置（自托管部署各实例不同,不硬编码）。
    let body = template::body_of(
        &delivery.event_type,
        delivery.project_key.as_deref(),
        delivery.task_key.as_deref(),
        delivery.wiki_id,
        &delivery.summary,
        &delivery.created_at,
        web_base_url,
    );
    // 构建消息:收件人来自投递快照（不查用户表）。
    let from_email = if cfg.from.trim().is_empty() {
        "noreply@projecty.local".to_owned()
    } else {
        cfg.from.trim().to_owned()
    };
    let from_name = cfg.from_name.as_deref().unwrap_or("朴捷 Projecty");
    let from_addr = format!("{from_name} <{from_email}>").parse::<lettre::message::Mailbox>()?;
    let to_addr = delivery.to_email.parse::<lettre::message::Mailbox>()?;
    let email = lettre::Message::builder()
        .from(from_addr)
        .to(to_addr)
        .subject(delivery.subject.clone())
        .header(lettre::message::header::ContentType::TEXT_HTML)
        .body(body)?;

    // 每次独立建连接（量小,省去连接池状态管理）——spawn_blocking 避免阻塞 async 调度。
    let cfg = cfg.clone();
    tokio::task::spawn_blocking(move || {
        let mailer = match build_transport(&cfg) {
            Ok(m) => m,
            Err(e) => return Err(anyhow::anyhow!("build smtp transport: {e}")),
        };
        mailer.send(&email)?;
        Ok(())
    })
    .await??;
    Ok(())
}

fn build_transport(cfg: &SmtpConfig) -> Result<SmtpTransport, lettre::transport::smtp::Error> {
    // 加密由端口决定（行业惯例，无需用户理解 STARTTLS/SSL 细节）：
    //   465 → SMTPS（隐式 TLS，Tls::Wrapper）
    //   587 → STARTTLS（先明文再升级，Tls::Required）
    //   其他（默认 25）→ 明文，内网自建 SMTP 兜底
    let port = cfg.port.unwrap_or(587);
    let mailer = match port {
        465 => SmtpTransport::relay(&cfg.host)?.port(465),
        587 => SmtpTransport::starttls_relay(&cfg.host)?.port(587),
        _ => SmtpTransport::builder_dangerous(&cfg.host).port(port),
    };
    if let (Some(username), Some(password)) = (cfg.username.as_deref(), cfg.password.as_deref()) {
        let creds = lettre::transport::smtp::authentication::Credentials::new(username.to_owned(), password.to_owned());
        return Ok(mailer.credentials(creds).build());
    }
    Ok(mailer.build())
}

/// 测试发送：给指定邮箱发一封 test.ping 邮件（SMTP 配置「测试连接」用）。
/// 不落 email_deliveries 队列，直接发送；失败把原因抛给调用方。
pub async fn send_test(recipient_email: &str, cfg: &SmtpConfig) -> Result<(), String> {
    if cfg.host.trim().is_empty() {
        return Err("未配置 SMTP 服务".to_owned());
    }
    let now = Utc::now();
    let body = template::body_of("test.ping", None, None, None, "这是一封测试邮件，收到说明 SMTP 配置正确。", &now, None);
    let from_email = if cfg.from.trim().is_empty() {
        "noreply@projecty.local".to_owned()
    } else {
        cfg.from.trim().to_owned()
    };
    let from_name = cfg.from_name.as_deref().unwrap_or("朴捷 Projecty");
    let from_addr = format!("{from_name} <{from_email}>").parse::<lettre::message::Mailbox>().map_err(|e| format!("发件人地址无效: {e}"))?;
    let to_addr = recipient_email.parse::<lettre::message::Mailbox>().map_err(|e| format!("收件人地址无效: {e}"))?;
    let email = lettre::Message::builder()
        .from(from_addr)
        .to(to_addr)
        .subject("[朴捷] 测试邮件")
        .header(lettre::message::header::ContentType::TEXT_HTML)
        .body(body)
        .map_err(|e| e.to_string())?;
    let cfg = cfg.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mailer = build_transport(&cfg)?;
        mailer.send(&email)?;
        Ok::<(), lettre::transport::smtp::Error>(())
    })
    .await
    .map_err(|e| e.to_string())?;
    result.map_err(|e| e.to_string())
}
