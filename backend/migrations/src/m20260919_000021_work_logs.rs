use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(WorkLogs::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(WorkLogs::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(WorkLogs::ProjectId).uuid().not_null())
                    .col(ColumnDef::new(WorkLogs::TaskId).uuid())
                    .col(ColumnDef::new(WorkLogs::UserId).uuid().not_null())
                    .col(ColumnDef::new(WorkLogs::WorkDate).date().not_null())
                    .col(ColumnDef::new(WorkLogs::Hours).decimal_len(6, 2).not_null())
                    .col(ColumnDef::new(WorkLogs::Description).string_len(500))
                    .col(ColumnDef::new(WorkLogs::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(WorkLogs::UpdatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(WorkLogs::DeletedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(WorkLogs::DeletedBy).uuid())
                    .col(ColumnDef::new(WorkLogs::DeleteReason).text())
                    .check(Expr::col(WorkLogs::Hours).gt(0).and(Expr::col(WorkLogs::Hours).lte(24)))
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_work_logs_project_date")
                    .table(WorkLogs::Table)
                    .col(WorkLogs::ProjectId)
                    .col(WorkLogs::WorkDate)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_work_logs_user_date")
                    .table(WorkLogs::Table)
                    .col(WorkLogs::UserId)
                    .col(WorkLogs::WorkDate)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(Index::create().if_not_exists().name("idx_work_logs_task").table(WorkLogs::Table).col(WorkLogs::TaskId).to_owned())
            .await?;

        manager
            .create_index(Index::create().if_not_exists().name("idx_work_logs_date").table(WorkLogs::Table).col(WorkLogs::WorkDate).to_owned())
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(Index::drop().if_exists().name("idx_work_logs_project_date").table(WorkLogs::Table).to_owned())
            .await?;
        manager.drop_index(Index::drop().if_exists().name("idx_work_logs_user_date").table(WorkLogs::Table).to_owned()).await?;
        manager.drop_index(Index::drop().if_exists().name("idx_work_logs_task").table(WorkLogs::Table).to_owned()).await?;
        manager.drop_index(Index::drop().if_exists().name("idx_work_logs_date").table(WorkLogs::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(WorkLogs::Table).if_exists().to_owned()).await
    }
}

#[derive(DeriveIden)]
enum WorkLogs {
    Table,
    Id,
    ProjectId,
    TaskId,
    UserId,
    WorkDate,
    Hours,
    Description,
    CreatedAt,
    UpdatedAt,
    DeletedAt,
    DeletedBy,
    DeleteReason,
}
