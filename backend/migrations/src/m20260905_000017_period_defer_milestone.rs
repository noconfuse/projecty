use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(Table::alter().table(Periods::Table).add_column(ColumnDef::new(Periods::MilestoneId).uuid()).to_owned())
            .await?;
        manager
            .create_index(Index::create().name("idx_periods_milestone").table(Periods::Table).col(Periods::MilestoneId).to_owned())
            .await?;
        // 顺延标记：保留旧周期关联并打时间戳，新增下一周期关联，天然形成跨周期足迹
        manager
            .alter_table(
                Table::alter()
                    .table(TaskPeriods::Table)
                    .add_column(ColumnDef::new(TaskPeriods::DeferredAt).timestamp_with_time_zone())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.alter_table(Table::alter().table(TaskPeriods::Table).drop_column(TaskPeriods::DeferredAt).to_owned()).await?;
        manager.drop_index(Index::drop().name("idx_periods_milestone").table(Periods::Table).to_owned()).await?;
        manager.alter_table(Table::alter().table(Periods::Table).drop_column(Periods::MilestoneId).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum Periods {
    Table,
    MilestoneId,
}

#[derive(DeriveIden)]
enum TaskPeriods {
    Table,
    DeferredAt,
}
