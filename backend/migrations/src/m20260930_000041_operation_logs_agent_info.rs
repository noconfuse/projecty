use sea_orm_migration::prelude::*;

/// operation_logs 审计增强: 外部 Agent 身份透传。
/// agent_info 是每次 MCP / OpenAPI 调用都有的元数据 (Agent 名/版本/模型),
/// JSONB 灵活扩展, 前端审计界面可按 Agent 名筛选。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs ADD COLUMN agent_info JSONB").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE operation_logs DROP COLUMN agent_info").await?;
        Ok(())
    }
}
