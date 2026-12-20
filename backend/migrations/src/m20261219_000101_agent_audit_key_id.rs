use sea_orm_migration::prelude::*;

/// 给 Agent 审计两张表补 api_key_id 维度（docs/07）。
///
/// 上报用 X-API-Key 鉴权，鉴权上下文里本来就有 key_id，但落库时只存了
/// user_id（凭证属主）。风险因此只能归到「人」，归不到「哪把 Key」——
/// 管理者要的是「哪些 Agent 有风险、对应哪把 Key、能直接撤销」。
///
/// 列 nullable：历史行没有 key_id，不回填、不假设，前端显示「未知 Key」。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(AgentRunTraces::Table)
                    .add_column(ColumnDef::new(AgentRunTraces::ApiKeyId).uuid())
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(AgentEgressEvents::Table)
                    .add_column(ColumnDef::new(AgentEgressEvents::ApiKeyId).uuid())
                    .to_owned(),
            )
            .await?;
        // 处置台按 key 聚合时间窗，索引 (key_id, started_at)。
        manager
            .create_index(
                Index::create()
                    .name("idx_agent_run_traces_key_time")
                    .table(AgentRunTraces::Table)
                    .col(AgentRunTraces::ApiKeyId)
                    .col(AgentRunTraces::StartedAt)
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 审计不可再生：只撤索引和列，不删表、不删数据。
        manager.drop_index(Index::drop().name("idx_agent_run_traces_key_time").to_owned()).await?;
        manager
            .alter_table(
                Table::alter()
                    .table(AgentEgressEvents::Table)
                    .drop_column(AgentEgressEvents::ApiKeyId)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(AgentRunTraces::Table)
                    .drop_column(AgentRunTraces::ApiKeyId)
                    .to_owned(),
            )
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum AgentRunTraces {
    Table,
    ApiKeyId,
    StartedAt,
}

#[derive(DeriveIden)]
enum AgentEgressEvents {
    Table,
    ApiKeyId,
}
