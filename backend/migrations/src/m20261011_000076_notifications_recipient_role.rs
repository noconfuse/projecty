use sea_orm_migration::prelude::*;

/// `notifications` 补 `recipient_role`（projecty-agent/docs/23 §7.6）：**这条通知为什么发给我**。
///
/// 取值：`assignee` / `reviewer` / `reporter` / `other`；告警类与文档类为 `NULL`（无任务角色）。
///
/// 为什么要这一列：`task_audience()` = 创建人 + 负责人 + 评审人 **三合一**，
/// 同一条 `task.status_changed` 发给三种人 —— 对创建人多半是「通知你一声」，
/// 对负责人才是「轮到你了」。而运行器（`agentd`）只能按事件名匹配，
/// 拿不到「我在这件事里是什么角色」⇒ 分不清该不该动手。
/// 角色**只有后端算得出来**（要拿收件人跟任务字段对一下），所以在这里落库、
/// 随事件通道（`agent_channel`）发出去，运行器再按 `rule.roles` 过滤。
///
/// ⚠️ 必须**可空**：告警类（`notify_alert`）与文档类（`notify_doc_*`）没有任务，
/// 给不出角色。用 `NOT NULL DEFAULT ''` 会把「没有角色」和「角色是空串」混成一件事。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE notifications ADD COLUMN IF NOT EXISTS recipient_role TEXT").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE notifications DROP COLUMN IF EXISTS recipient_role").await?;
        Ok(())
    }
}
