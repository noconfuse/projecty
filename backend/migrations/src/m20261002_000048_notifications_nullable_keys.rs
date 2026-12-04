use sea_orm_migration::prelude::*;

/// notifications 的 task_key / project_key 放宽为 nullable（docs/16 §4.3，三期-b）。
/// 既有 5 种任务事件 kind 继续写非空；新 kind risk_alert 允许无任务归属（平台级事件）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE notifications ALTER COLUMN task_key DROP NOT NULL").await?;
        conn.execute_unprepared("ALTER TABLE notifications ALTER COLUMN project_key DROP NOT NULL").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        // 回退前把 NULL 兜底为空串，避免 NOT NULL 加回失败
        conn.execute_unprepared("UPDATE notifications SET task_key = '' WHERE task_key IS NULL").await?;
        conn.execute_unprepared("UPDATE notifications SET project_key = '' WHERE project_key IS NULL").await?;
        conn.execute_unprepared("ALTER TABLE notifications ALTER COLUMN task_key SET NOT NULL").await?;
        conn.execute_unprepared("ALTER TABLE notifications ALTER COLUMN project_key SET NOT NULL").await?;
        Ok(())
    }
}
