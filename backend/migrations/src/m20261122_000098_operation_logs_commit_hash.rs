use sea_orm_migration::prelude::*;

/// operation_logs 增加 `commit_hash`：agent 完成代码工作后结构化声明归属时带上 commit hash，
/// 用它做幂等键 —— agent 重试 / 重放声明时只落一条记录，不产生重复噪音。
///
/// - 部分唯一索引只约束非空值：agent 没给 commit hash 时（描述性工作声明）落 NULL，
///   允许多条，不受唯一约束。
/// - 只写新建日志，历史行为 NULL 且不回溯：那时还没有这个字段，猜不出来。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN IF NOT EXISTS commit_hash VARCHAR(64) NULL")
            .await?;
        db.execute_unprepared(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_operation_logs_commit_hash ON operation_logs(commit_hash) WHERE commit_hash IS NOT NULL",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP INDEX IF EXISTS idx_operation_logs_commit_hash").await?;
        // 故意不删列：审计数据不可再生，回滚只撤索引，保留列与数据。
        Ok(())
    }
}
