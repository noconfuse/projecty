use sea_orm_migration::prelude::*;

/// 审批单改成**按字段**判冲突（2026-10-25）：
///
/// 背景：原来批准时用挂单时刻的 `task.updated_at` 做整行乐观锁，任务上任何一次无关改动
/// （哪怕只改了标题）都会让所有在途审批单永久失效。Agent 连续调几次改排期，就会堆出一串
/// 互相打架的审批单，批哪张都 409。
///
/// 本迁移补两列：
/// - `fields`：这张单实际改动的字段 key（如 ["due_at"]）。
/// - `base_values`：这些字段在**挂单时**的值（批准时逐字段比对，只有被改过的字段才判冲突）。
///
/// 迁移前挂下的老单两列取默认值（空），批准仍走整行快照判定（见 pending_change::approve 的
/// legacy 分支）——不能凭空补基线，否则会拿错旧值放行。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE pending_changes ADD COLUMN IF NOT EXISTS fields JSONB NOT NULL DEFAULT '[]'::jsonb")
            .await?;
        db.execute_unprepared("ALTER TABLE pending_changes ADD COLUMN IF NOT EXISTS base_values JSONB NOT NULL DEFAULT '{}'::jsonb")
            .await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_pending_changes_task ON pending_changes (task_id, status)")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP INDEX IF EXISTS idx_pending_changes_task").await?;
        db.execute_unprepared("ALTER TABLE pending_changes DROP COLUMN IF EXISTS base_values").await?;
        db.execute_unprepared("ALTER TABLE pending_changes DROP COLUMN IF EXISTS fields").await?;
        Ok(())
    }
}
