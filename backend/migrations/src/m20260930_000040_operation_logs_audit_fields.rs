use sea_orm_migration::prelude::*;

/// operation_logs 审计增强四字段:
///   request_source  — 调用入口 (web/mcp/openapi/system), 让审计员一眼区分"浏览器点的 vs MCP 调的"
///   api_key_id      — 通过 API Key 认证时记录是哪把 Key (哪个 Agent 来源)
///   input_snapshot  — MCP / OpenAPI 调用入参快照, 排查 Agent 幻觉时知道"它拿到了什么"
///   output_snapshot — MCP / OpenAPI 调用返回快照, 排查 Agent 幻觉时知道"它收到了什么返回"
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN request_source TEXT NOT NULL DEFAULT 'web'").await?;
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN api_key_id UUID").await?;
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN input_snapshot JSONB").await?;
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN output_snapshot JSONB").await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN request_source, DROP COLUMN api_key_id, DROP COLUMN input_snapshot, DROP COLUMN output_snapshot")
            .await?;
        Ok(())
    }
}
