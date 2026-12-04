use sea_orm_migration::prelude::*;

/// operation_logs 增加 result 字段（docs/16 §2.2，三期-a）。
///   success — 操作成功落库（历史数据默认回填）
///   blocked — 操作被流转规则拒绝（L-6.4：失败操作也留痕）
/// 带 DB 默认值，存量 34 处 ActiveModel 字面构造零改动。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE operation_logs ADD COLUMN result varchar(16) NOT NULL DEFAULT 'success'")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("ALTER TABLE operation_logs DROP COLUMN result").await?;
        Ok(())
    }
}
