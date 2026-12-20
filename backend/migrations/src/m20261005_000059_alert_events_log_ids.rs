use sea_orm_migration::prelude::*;

/// alert_events 关联审计日志样本 (docs/18 §4):
/// A 系列告警命中的是聚合事件, 样本日志 id (最多 20 条) 存入 log_ids,
/// 前端「查看关联日志」按 id 集合精确跳转, 不再只靠时间窗模糊定位。
/// H 系列沿用 log_id 单列 (一条日志一条告警), 同时冗余进 log_ids 便于统一读取。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE alert_events ADD COLUMN log_ids JSONB NULL").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE alert_events DROP COLUMN log_ids").await?;
        Ok(())
    }
}
