use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(WebhookSubscriptions::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(WebhookSubscriptions::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(WebhookSubscriptions::ProjectId).uuid())
                    .col(ColumnDef::new(WebhookSubscriptions::UserId).uuid().not_null())
                    .col(ColumnDef::new(WebhookSubscriptions::Url).string_len(500).not_null())
                    .col(ColumnDef::new(WebhookSubscriptions::Secret).string_len(255))
                    .col(ColumnDef::new(WebhookSubscriptions::Events).json_binary().not_null())
                    .col(ColumnDef::new(WebhookSubscriptions::IsActive).boolean().not_null().default(true))
                    .col(ColumnDef::new(WebhookSubscriptions::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(WebhookSubscriptions::UpdatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(WebhookSubscriptions::DeletedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(WebhookSubscriptions::DeletedBy).uuid())
                    .col(ColumnDef::new(WebhookSubscriptions::DeleteReason).text())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_webhook_subs_project")
                    .table(WebhookSubscriptions::Table)
                    .col(WebhookSubscriptions::ProjectId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_webhook_subs_user")
                    .table(WebhookSubscriptions::Table)
                    .col(WebhookSubscriptions::UserId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(Index::drop().if_exists().name("idx_webhook_subs_project").table(WebhookSubscriptions::Table).to_owned())
            .await?;
        manager
            .drop_index(Index::drop().if_exists().name("idx_webhook_subs_user").table(WebhookSubscriptions::Table).to_owned())
            .await?;
        manager.drop_table(Table::drop().table(WebhookSubscriptions::Table).if_exists().to_owned()).await
    }
}

#[derive(DeriveIden)]
enum WebhookSubscriptions {
    Table,
    Id,
    ProjectId,
    UserId,
    Url,
    Secret,
    Events,
    IsActive,
    CreatedAt,
    UpdatedAt,
    DeletedAt,
    DeletedBy,
    DeleteReason,
}
