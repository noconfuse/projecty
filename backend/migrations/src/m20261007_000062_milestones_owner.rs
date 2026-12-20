//! 里程碑加 owner_user_id 字段 (可选, NULL 时前端 fallback 到项目负责人)。
//! 改走原生 SQL 以使用 IF NOT EXISTS: 开发阶段曾手动 apply 过此列, fluent API 生成的
//! ALTER TABLE ADD COLUMN 无法重复执行。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE milestones ADD COLUMN IF NOT EXISTS owner_user_id uuid NULL REFERENCES users(id) ON DELETE SET NULL")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE milestones DROP COLUMN IF EXISTS owner_user_id").await?;
        Ok(())
    }
}
