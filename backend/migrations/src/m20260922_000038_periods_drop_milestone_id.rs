use sea_orm_migration::prelude::*;

/// 砍掉周期-里程碑挂接:里程碑与周期改为正交维度,里程碑进度只认任务直挂(tasks.milestone_id)。
/// periods.milestone_id 这条轨道的语义从未计入任何统计(里程碑进度只聚合 tasks),纯展示位,直接删除。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_index(Index::drop().name("idx_periods_milestone").table(Periods::Table).to_owned()).await?;
        manager.alter_table(Table::alter().table(Periods::Table).drop_column(Periods::MilestoneId).to_owned()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(Table::alter().table(Periods::Table).add_column(ColumnDef::new(Periods::MilestoneId).uuid()).to_owned())
            .await?;
        manager
            .create_index(Index::create().name("idx_periods_milestone").table(Periods::Table).col(Periods::MilestoneId).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Periods {
    Table,
    MilestoneId,
}
