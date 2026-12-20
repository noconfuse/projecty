use sea_orm_migration::prelude::*;

/// 邮件偏好简化（docs/19 §5 修订）：偏好范围与站内通知完全一致，
/// 用户只需一个布尔开关「是否接收邮件通知」，不再按事件类型选择数组。
/// 把 000068 引入的 `users.email_notify_events`（jsonb 数组）演进为 `email_notify_enabled`（bool）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE users DROP COLUMN IF EXISTS email_notify_events").await?;
        db.execute_unprepared("ALTER TABLE users ADD COLUMN IF NOT EXISTS email_notify_enabled bool NOT NULL DEFAULT false")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE users DROP COLUMN IF EXISTS email_notify_enabled").await?;
        db.execute_unprepared("ALTER TABLE users ADD COLUMN IF NOT EXISTS email_notify_events jsonb NULL").await?;
        Ok(())
    }
}
