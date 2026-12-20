use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ApiKeys::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(ApiKeys::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(ApiKeys::UserId).uuid().not_null())
                    .col(ColumnDef::new(ApiKeys::Name).string_len(120).not_null())
                    .col(ColumnDef::new(ApiKeys::KeyPrefix).string_len(32).not_null())
                    .col(ColumnDef::new(ApiKeys::KeyHash).string_len(255).not_null().unique_key())
                    .col(ColumnDef::new(ApiKeys::LastUsedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(ApiKeys::ExpiresAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(ApiKeys::RevokedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(ApiKeys::RevokedBy).uuid())
                    .col(ColumnDef::new(ApiKeys::CreatedAt).timestamp_with_time_zone().not_null())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(Index::create().if_not_exists().name("idx_api_keys_user").table(ApiKeys::Table).col(ApiKeys::UserId).to_owned())
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_index(Index::drop().if_exists().name("idx_api_keys_user").table(ApiKeys::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ApiKeys::Table).if_exists().to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ApiKeys {
    Table,
    Id,
    UserId,
    Name,
    KeyPrefix,
    KeyHash,
    LastUsedAt,
    ExpiresAt,
    RevokedAt,
    RevokedBy,
    CreatedAt,
}
