use sea_orm_migration::prelude::*;

/// operation_logs hash 链: 每条记录的 hash 依赖上一条记录的 hash, 防篡改。
/// - hash_prev: 上一条日志的 hash_self (NULL=第一条或历史数据回填前)
/// - hash_self: 对当前记录全部业务字段(除 hash_prev/hash_self)序列化后 SHA-256
/// 启动时会校验链完整性, 断链则告警 (alert_events)。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN hash_prev VARCHAR(64) NULL").await?;
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN hash_self VARCHAR(64) NOT NULL DEFAULT ''").await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_operation_logs_hash_self ON operation_logs(hash_self)").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP INDEX IF EXISTS idx_operation_logs_hash_self").await?;
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN hash_self").await?;
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN hash_prev").await?;
        Ok(())
    }
}
