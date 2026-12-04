use sea_orm_migration::prelude::*;

/// 文档变更通知的**深链目标**（docs/15 §7 预留的接收人规则落地）：
/// - `notifications.wiki_id`：点站内通知要落到**文档页**，而既有 `task_key` 只能指向任务，
///   且接收人来自**多条**关联任务 ⇒ 必须单独一列。
/// - `email_deliveries.wiki_id`：邮件正文里的「打开文档」链接同理。
///
/// 两列都可空 —— 既有 8 种任务类通知/投递保持 NULL。**不加外键**：`wikis` 是软删除
/// （`deleted_at`），且与 `wikis.scope_id` 的既有约定一致（同样无外键）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE notifications ADD COLUMN IF NOT EXISTS wiki_id UUID").await?;
        conn.execute_unprepared("ALTER TABLE email_deliveries ADD COLUMN IF NOT EXISTS wiki_id UUID").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE notifications DROP COLUMN IF EXISTS wiki_id").await?;
        conn.execute_unprepared("ALTER TABLE email_deliveries DROP COLUMN IF EXISTS wiki_id").await?;
        Ok(())
    }
}
