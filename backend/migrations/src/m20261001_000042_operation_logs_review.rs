use sea_orm_migration::prelude::*;

/// operation_logs 人工纠偏字段: 审计员可以标记一条 Agent/OpenAPI 产生的操作日志,
/// 并在必要时把被操作的 task 还原回操作前状态。review_status 的枚举约束在 Rust 侧维护。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN review_status TEXT NOT NULL DEFAULT 'none'").await?;
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN review_note TEXT NULL").await?;
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN reviewed_by UUID NULL REFERENCES users(id)").await?;
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN reviewed_at TIMESTAMPTZ NULL").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN reviewed_at").await?;
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN reviewed_by").await?;
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN review_note").await?;
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN review_status").await?;
        Ok(())
    }
}
