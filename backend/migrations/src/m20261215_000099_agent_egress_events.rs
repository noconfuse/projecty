use sea_orm_migration::prelude::*;

/// Agent 出站审计事件（docs/07 P2）。
///
/// 数据源是本机的 `~/.projecty/projecty/egress/<date>.jsonl`，由员工机器上的朴捷助手
/// 批量上报到**客户内网**的朴捷网站端。数据是客户自己的，不经厂商服务器。
///
/// 只存元数据（目标 / 决定 / 规则 / 方向 / 风险标签），**不存请求 body** ——
/// 审计本身不能成为第二个泄露源。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(AgentEgressEvents::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(AgentEgressEvents::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(AgentEgressEvents::UserId).uuid().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::RunId).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Actor).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Source).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Target).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Method).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Decision).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Direction).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Risk).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Rule).string().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::Skill).string())
                    .col(ColumnDef::new(AgentEgressEvents::OccurredAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(AgentEgressEvents::CreatedAt).timestamp_with_time_zone().not_null())
                    .to_owned(),
            )
            .await?;

        // 幂等唯一键：离线补传 / 重试会产生重复事件，靠这五列去重，
        // 避免同一条审计在库里堆多份。
        manager
            .create_index(
                Index::create()
                    .name("uq_agent_egress_dedupe")
                    .table(AgentEgressEvents::Table)
                    .col(AgentEgressEvents::UserId)
                    .col(AgentEgressEvents::RunId)
                    .col(AgentEgressEvents::OccurredAt)
                    .col(AgentEgressEvents::Target)
                    .col(AgentEgressEvents::Rule)
                    .unique()
                    .to_owned(),
            )
            .await?;

        // 常见查询：按用户 + 时间倒序（审计页默认视图）、按风险等级筛、按 run 聚合。
        manager
            .create_index(
                Index::create()
                    .name("idx_agent_egress_user_time")
                    .table(AgentEgressEvents::Table)
                    .col(AgentEgressEvents::UserId)
                    .col(AgentEgressEvents::OccurredAt)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_agent_egress_risk")
                    .table(AgentEgressEvents::Table)
                    .col(AgentEgressEvents::Risk)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_agent_egress_run")
                    .table(AgentEgressEvents::Table)
                    .col(AgentEgressEvents::RunId)
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 审计数据不可再生：回滚不删表，只撤索引（与 operation_logs 同一纪律）。
        manager
            .drop_index(Index::drop().name("uq_agent_egress_dedupe").to_owned())
            .await?;
        manager
            .drop_index(Index::drop().name("idx_agent_egress_run").to_owned())
            .await?;
        manager
            .drop_index(Index::drop().name("idx_agent_egress_risk").to_owned())
            .await?;
        manager
            .drop_index(Index::drop().name("idx_agent_egress_user_time").to_owned())
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum AgentEgressEvents {
    Table,
    Id,
    UserId,
    RunId,
    Actor,
    Source,
    Target,
    Method,
    Decision,
    Direction,
    Risk,
    Rule,
    Skill,
    OccurredAt,
    CreatedAt,
}
