use sea_orm_migration::prelude::*;

/// 邮件通知（docs/19）：邮件 = 站内通知外发通道。
///
/// 三处改动：
/// 1. `users.email_notify_events`：用户开启的邮件通知事件类型数组（NULL/空 = 不接收，默认关闭）；
/// 2. `email_deliveries`：邮件投递队列（异步 worker + 指数退避重试），与 webhook_deliveries 平行；
/// 3. `system_settings` 加 SMTP 配置两列（沿用单例行，与 kill_switch 并存）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE users ADD COLUMN IF NOT EXISTS email_notify_events jsonb NULL").await?;
        db.execute_unprepared(
            r#"CREATE TABLE IF NOT EXISTS email_deliveries (
                 id              uuid PRIMARY KEY,
                 user_id         uuid NOT NULL,
                 notification_id uuid,
                 event_type      varchar(64)  NOT NULL,
                 project_key     varchar(64),
                 task_key        varchar(64),
                 summary         varchar(500) NOT NULL,
                 subject         varchar(200) NOT NULL,
                 to_email        varchar(255) NOT NULL,
                 status          varchar(16)  NOT NULL DEFAULT 'pending',
                 attempts        int NOT NULL DEFAULT 0,
                 next_retry_at   timestamptz,
                 sent_at         timestamptz,
                 created_at      timestamptz  NOT NULL,
                 updated_at      timestamptz  NOT NULL
               )"#,
        )
        .await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_email_deliveries_status_next ON email_deliveries (status, next_retry_at)")
            .await?;
        // system_settings 单例行加 SMTP 配置
        db.execute_unprepared("ALTER TABLE system_settings ADD COLUMN IF NOT EXISTS smtp_enabled bool NOT NULL DEFAULT false")
            .await?;
        db.execute_unprepared("ALTER TABLE system_settings ADD COLUMN IF NOT EXISTS smtp_config jsonb NULL").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE users DROP COLUMN IF EXISTS email_notify_events").await?;
        db.execute_unprepared("DROP TABLE IF EXISTS email_deliveries").await?;
        db.execute_unprepared("ALTER TABLE system_settings DROP COLUMN IF EXISTS smtp_enabled").await?;
        db.execute_unprepared("ALTER TABLE system_settings DROP COLUMN IF EXISTS smtp_config").await?;
        Ok(())
    }
}
