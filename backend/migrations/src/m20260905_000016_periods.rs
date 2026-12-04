use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Periods::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Periods::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(Periods::ProjectId).uuid().not_null())
                    .col(ColumnDef::new(Periods::Name).string_len(160).not_null())
                    .col(ColumnDef::new(Periods::Status).string_len(16).not_null().default("planned"))
                    .col(ColumnDef::new(Periods::StartDate).date().null())
                    .col(ColumnDef::new(Periods::EndDate).date().null())
                    .col(ColumnDef::new(Periods::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(Periods::UpdatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(Periods::DeletedAt).timestamp_with_time_zone().null())
                    .col(ColumnDef::new(Periods::DeletedBy).uuid().null())
                    .col(ColumnDef::new(Periods::DeleteReason).string_len(500).null())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(Index::create().name("idx_periods_project").table(Periods::Table).col(Periods::ProjectId).to_owned())
            .await?;
        // 同一项目同时至多一个未删除的开启中周期（部分唯一索引，DB 层兜底并发）
        manager
            .create_index(
                Index::create()
                    .name("uq_periods_project_active")
                    .table(Periods::Table)
                    .col(Periods::ProjectId)
                    .unique()
                    .cond_where(
                        Condition::all()
                            .add(Expr::col((Periods::Table, Periods::Status)).eq("active"))
                            .add(Expr::col((Periods::Table, Periods::DeletedAt)).is_null()),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(TaskPeriods::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(TaskPeriods::TaskId).uuid().not_null())
                    .col(ColumnDef::new(TaskPeriods::PeriodId).uuid().not_null())
                    .col(ColumnDef::new(TaskPeriods::CreatedAt).timestamp_with_time_zone().not_null())
                    .primary_key(Index::create().col(TaskPeriods::TaskId).col(TaskPeriods::PeriodId))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(Index::create().name("idx_task_periods_period").table(TaskPeriods::Table).col(TaskPeriods::PeriodId).to_owned())
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(TaskPeriods::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(Periods::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum Periods {
    Table,
    Id,
    ProjectId,
    Name,
    Status,
    StartDate,
    EndDate,
    CreatedAt,
    UpdatedAt,
    DeletedAt,
    DeletedBy,
    DeleteReason,
}

#[derive(DeriveIden)]
enum TaskPeriods {
    Table,
    TaskId,
    PeriodId,
    CreatedAt,
}
