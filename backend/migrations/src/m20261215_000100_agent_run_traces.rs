use sea_orm_migration::prelude::*;

/// Agent 执行链路（docs/07 P2）。
///
/// 与 agent_egress_events（散点事件）并存：这张表存**一轮执行的完整叙事**
/// （有序步骤 + 判定），网站端据此做 E 系列因果风险规则。
///
/// 只存元数据 + 指令哈希，不存用户指令原文 / 请求 body。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(AgentRunTraces::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(AgentRunTraces::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(AgentRunTraces::UserId).uuid().not_null())
                    .col(ColumnDef::new(AgentRunTraces::RunId).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Actor).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Connection).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Trigger).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Client).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Verdict).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Risk).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Flags).string().not_null())
                    .col(ColumnDef::new(AgentRunTraces::StepCount).integer().not_null())
                    .col(ColumnDef::new(AgentRunTraces::Trace).json())
                    .col(ColumnDef::new(AgentRunTraces::StartedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(AgentRunTraces::EndedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(AgentRunTraces::CreatedAt).timestamp_with_time_zone().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("uq_agent_run_traces_run")
                    .table(AgentRunTraces::Table)
                    .col(AgentRunTraces::RunId)
                    .unique()
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_agent_run_traces_user_time")
                    .table(AgentRunTraces::Table)
                    .col(AgentRunTraces::UserId)
                    .col(AgentRunTraces::StartedAt)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_agent_run_traces_risk")
                    .table(AgentRunTraces::Table)
                    .col(AgentRunTraces::Risk)
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 审计不可再生：只撤索引，不删表。
        manager.drop_index(Index::drop().name("idx_agent_run_traces_risk").to_owned()).await?;
        manager.drop_index(Index::drop().name("idx_agent_run_traces_user_time").to_owned()).await?;
        manager.drop_index(Index::drop().name("uq_agent_run_traces_run").to_owned()).await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum AgentRunTraces {
    Table,
    Id,
    UserId,
    RunId,
    Actor,
    Connection,
    Trigger,
    Client,
    Verdict,
    Risk,
    Flags,
    StepCount,
    Trace,
    StartedAt,
    EndedAt,
    CreatedAt,
}
