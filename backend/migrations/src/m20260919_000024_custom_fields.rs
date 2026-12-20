use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // —— custom_field_definitions ——
        manager
            .create_table(
                Table::create()
                    .table(CustomFieldDefinitions::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(CustomFieldDefinitions::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(CustomFieldDefinitions::ProjectId).uuid().not_null())
                    .col(ColumnDef::new(CustomFieldDefinitions::FieldKey).string_len(64).not_null())
                    .col(ColumnDef::new(CustomFieldDefinitions::FieldName).string_len(128).not_null())
                    .col(ColumnDef::new(CustomFieldDefinitions::FieldType).string_len(32).not_null())
                    .col(ColumnDef::new(CustomFieldDefinitions::Options).json_binary())
                    .col(ColumnDef::new(CustomFieldDefinitions::DefaultValue).json_binary())
                    .col(ColumnDef::new(CustomFieldDefinitions::IsRequired).boolean().not_null().default(false))
                    .col(ColumnDef::new(CustomFieldDefinitions::SortOrder).integer().not_null().default(0))
                    .col(ColumnDef::new(CustomFieldDefinitions::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(CustomFieldDefinitions::UpdatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(CustomFieldDefinitions::DeletedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(CustomFieldDefinitions::DeletedBy).uuid())
                    .col(ColumnDef::new(CustomFieldDefinitions::DeleteReason).text())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_cfd_project")
                    .table(CustomFieldDefinitions::Table)
                    .col(CustomFieldDefinitions::ProjectId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_cfd_project_key")
                    .table(CustomFieldDefinitions::Table)
                    .col(CustomFieldDefinitions::ProjectId)
                    .col(CustomFieldDefinitions::FieldKey)
                    .unique()
                    .to_owned(),
            )
            .await?;

        // —— custom_field_values ——
        manager
            .create_table(
                Table::create()
                    .table(CustomFieldValues::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(CustomFieldValues::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(CustomFieldValues::TaskId).uuid().not_null())
                    .col(ColumnDef::new(CustomFieldValues::FieldId).uuid().not_null())
                    .col(ColumnDef::new(CustomFieldValues::Value).json_binary().not_null())
                    .col(ColumnDef::new(CustomFieldValues::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(CustomFieldValues::UpdatedAt).timestamp_with_time_zone().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_cfv_task_field")
                    .table(CustomFieldValues::Table)
                    .col(CustomFieldValues::TaskId)
                    .col(CustomFieldValues::FieldId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_cfv_field")
                    .table(CustomFieldValues::Table)
                    .col(CustomFieldValues::FieldId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_index(Index::drop().if_exists().name("idx_cfv_field").table(CustomFieldValues::Table).to_owned()).await?;
        manager
            .drop_index(Index::drop().if_exists().name("idx_cfv_task_field").table(CustomFieldValues::Table).to_owned())
            .await?;
        manager.drop_table(Table::drop().table(CustomFieldValues::Table).if_exists().to_owned()).await?;

        manager
            .drop_index(Index::drop().if_exists().name("idx_cfd_project_key").table(CustomFieldDefinitions::Table).to_owned())
            .await?;
        manager
            .drop_index(Index::drop().if_exists().name("idx_cfd_project").table(CustomFieldDefinitions::Table).to_owned())
            .await?;
        manager.drop_table(Table::drop().table(CustomFieldDefinitions::Table).if_exists().to_owned()).await
    }
}

#[derive(DeriveIden)]
enum CustomFieldDefinitions {
    Table,
    Id,
    ProjectId,
    FieldKey,
    FieldName,
    FieldType,
    Options,
    DefaultValue,
    IsRequired,
    SortOrder,
    CreatedAt,
    UpdatedAt,
    DeletedAt,
    DeletedBy,
    DeleteReason,
}

#[derive(DeriveIden)]
enum CustomFieldValues {
    Table,
    Id,
    TaskId,
    FieldId,
    Value,
    CreatedAt,
    UpdatedAt,
}
