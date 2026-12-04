use sea_orm_migration::prelude::*;

/// 通知表加 risk_level：风险告警（risk_alert）通知携带告警等级快照（low/medium/high/critical），
/// 通知列表条目可直接展示等级徽标，不用再回查 alert_events。
/// 非告警类通知恒为 NULL；不加 CHECK（与 type 列同约定，词表由应用层收口）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE notifications ADD COLUMN IF NOT EXISTS risk_level TEXT")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("ALTER TABLE notifications DROP COLUMN IF EXISTS risk_level").await?;
        Ok(())
    }
}
