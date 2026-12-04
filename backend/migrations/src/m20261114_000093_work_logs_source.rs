use sea_orm_migration::prelude::*;

/// work_logs 增加 `source`，区分「人报的工时」与「系统按预估补的工时」。
///
/// 背景：任务进完成列时如果没有工时记录，会在同一事务里按预估工时补一条。
/// 这条记录原本和人手工录的混在一张表里，只有 description 文案（「完成任务 X 自动登记」）
/// 能分辨，于是：
/// 1. `actual_hours_sum` 把预估当实际求和，项目概览里 estimated 与 actual 相互印证，
///    从数字上看不出异常；
/// 2. 分日录入与完成时一次性补录是两种口径，重复写入无法识别。
///
/// 所以这里补两件事：
/// - `source`：manual（人给的数）/ auto（系统按预估推断）；
/// - 部分唯一索引：每个任务至多一条未删除的 auto 记录，重开再完成不会写第二条。
///
/// 历史数据不回溯打标：靠 description 猜来源并不可靠，且一旦猜错会让唯一索引建不上。
/// 旧记录一律为 manual，语义上偏保守（宁可当成真的）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE work_logs ADD COLUMN IF NOT EXISTS source TEXT NOT NULL DEFAULT 'manual'")
            .await?;
        db.execute_unprepared(
            "CREATE UNIQUE INDEX IF NOT EXISTS uq_work_logs_task_auto \
             ON work_logs (task_id) WHERE source = 'auto' AND deleted_at IS NULL",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP INDEX IF EXISTS uq_work_logs_task_auto").await?;
        db.execute_unprepared("ALTER TABLE work_logs DROP COLUMN IF EXISTS source").await?;
        Ok(())
    }
}
