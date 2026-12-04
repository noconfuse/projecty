use sea_orm_migration::prelude::*;

/// operation_logs 增加 (api_key_id, created_at) 索引（docs/14 §7 一期）。
/// 异常检测 A4/A5/A6 按 api_key_id 做时间窗口聚合，现仅 project_id/task_id
/// 两个时序索引，无此索引会退化为全表扫。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE INDEX idx_operation_logs_api_key_created ON operation_logs(api_key_id, created_at)")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP INDEX IF EXISTS idx_operation_logs_api_key_created").await?;
        Ok(())
    }
}
