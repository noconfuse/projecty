use sea_orm_migration::prelude::*;

/// 看板列（project_statuses）补 `updated_at`（docs/21 第 4 层乐观锁）。
///
/// 它是仓库里**唯一一个没有 `updated_at` 的可写实体** —— 乐观锁统一拿 `updated_at`
/// 当版本键（不新增 `version` 列），所以必须补齐。
///
/// 加 `NOT NULL` 列按三步走：加可空列（不阻塞存量）→ 用 `created_at` 回填存量
/// （而不是迁移执行时间，语义才对）→ 补 DB 默认值 + 收紧 `NOT NULL`。
/// 新列带 DB 默认值 ⇒ 各处显式 `ActiveModel { .. }` 构造点**不用改**。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("ALTER TABLE project_statuses ADD COLUMN IF NOT EXISTS updated_at TIMESTAMPTZ").await?;
        db.execute_unprepared("UPDATE project_statuses SET updated_at = created_at WHERE updated_at IS NULL").await?;
        db.execute_unprepared("ALTER TABLE project_statuses ALTER COLUMN updated_at SET DEFAULT now()").await?;
        db.execute_unprepared("ALTER TABLE project_statuses ALTER COLUMN updated_at SET NOT NULL").await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE project_statuses DROP COLUMN IF EXISTS updated_at").await?;
        Ok(())
    }
}
