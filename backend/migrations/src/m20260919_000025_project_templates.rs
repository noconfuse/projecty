use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ProjectTemplates::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(ProjectTemplates::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(ProjectTemplates::Name).string_len(128).not_null())
                    .col(ColumnDef::new(ProjectTemplates::Description).text())
                    .col(ColumnDef::new(ProjectTemplates::IsBuiltin).boolean().not_null().default(false))
                    .col(ColumnDef::new(ProjectTemplates::OwnerUserId).uuid())
                    .col(ColumnDef::new(ProjectTemplates::Config).json_binary().not_null())
                    .col(ColumnDef::new(ProjectTemplates::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(ProjectTemplates::UpdatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(ProjectTemplates::DeletedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(ProjectTemplates::DeletedBy).uuid())
                    .col(ColumnDef::new(ProjectTemplates::DeleteReason).text())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_project_templates_owner")
                    .table(ProjectTemplates::Table)
                    .col(ProjectTemplates::OwnerUserId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_project_templates_builtin")
                    .table(ProjectTemplates::Table)
                    .col(ProjectTemplates::IsBuiltin)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(Index::drop().if_exists().name("idx_project_templates_builtin").table(ProjectTemplates::Table).to_owned())
            .await?;
        manager
            .drop_index(Index::drop().if_exists().name("idx_project_templates_owner").table(ProjectTemplates::Table).to_owned())
            .await?;
        manager.drop_table(Table::drop().table(ProjectTemplates::Table).if_exists().to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ProjectTemplates {
    Table,
    Id,
    Name,
    Description,
    IsBuiltin,
    OwnerUserId,
    Config,
    CreatedAt,
    UpdatedAt,
    DeletedAt,
    DeletedBy,
    DeleteReason,
}
