use sea_orm_migration::prelude::*;

/// operation_logs 增加 `request_id`：把审计记录和访问日志（`x-request-id`）对齐到同一坐标。
///
/// 背景：访问日志里已经带 request_id，但审计表没有这一列 —— 用户拿着一个请求号来问
/// 「刚才那次操作到底写了什么」时，只能在日志里翻时间窗，再人工比对接口与落库记录。
///
/// - 只写**新建**的日志，历史行为 NULL 且不回溯：当时根本没有这个值，猜不出来；
/// - 加索引是为了「按 request_id 反查这次请求产生的全部审计记录」——这是它唯一的用法。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN IF NOT EXISTS request_id VARCHAR(64) NULL")
            .await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_operation_logs_request_id ON operation_logs(request_id)")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP INDEX IF EXISTS idx_operation_logs_request_id").await?;
        // **故意不删列**：审计数据不可再生，一旦 drop column，上线后积累的 request_id
        // 全部丢失且无法恢复。回滚只撤索引（性能回退到全表扫），把列连同数据留下；
        // 重新 up 时 `ADD COLUMN IF NOT EXISTS` 会复用既有列，数据完好。
        // 代价：回滚后库里多一列无用字段（NULL/旧值都无害），远小于丢审计关联的风险。
        Ok(())
    }
}
