use sea_orm_migration::prelude::*;

/// 告警通知（risk_alert）的**深链目标日志**：H 系列告警由单条操作日志触发，
/// 前端点击通知要落到审计列表并打开该日志详情 —— 此前通知点击一律跳「异常事件」tab
/// （那里只有 A 系列聚合事件），H 系列告警永远找不到对应条目。
/// 可空：A 系列告警与其他类型通知保持 NULL。**不加外键**：operation_logs 是审计流水，
/// 与 wiki_id 列的既有约定一致（同样无外键）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE notifications ADD COLUMN IF NOT EXISTS log_id UUID").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE notifications DROP COLUMN IF EXISTS log_id").await?;
        Ok(())
    }
}
