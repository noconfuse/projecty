use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(WebhookDeliveries::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(WebhookDeliveries::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(WebhookDeliveries::SubscriptionId).uuid().not_null())
                    .col(ColumnDef::new(WebhookDeliveries::NotificationId).uuid())
                    .col(ColumnDef::new(WebhookDeliveries::EventType).string_len(64).not_null())
                    .col(ColumnDef::new(WebhookDeliveries::ProjectKey).string_len(32))
                    .col(ColumnDef::new(WebhookDeliveries::Payload).json_binary().not_null())
                    .col(ColumnDef::new(WebhookDeliveries::Status).string_len(16).not_null().default("pending"))
                    .col(ColumnDef::new(WebhookDeliveries::ResponseCode).integer())
                    .col(ColumnDef::new(WebhookDeliveries::ResponseBody).text())
                    .col(ColumnDef::new(WebhookDeliveries::Attempts).integer().not_null().default(0))
                    .col(ColumnDef::new(WebhookDeliveries::NextRetryAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(WebhookDeliveries::DeliveredAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(WebhookDeliveries::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(WebhookDeliveries::UpdatedAt).timestamp_with_time_zone().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_webhook_deliveries_status")
                    .table(WebhookDeliveries::Table)
                    .col(WebhookDeliveries::Status)
                    .col(WebhookDeliveries::NextRetryAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_webhook_deliveries_sub")
                    .table(WebhookDeliveries::Table)
                    .col(WebhookDeliveries::SubscriptionId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_webhook_deliveries_notif")
                    .table(WebhookDeliveries::Table)
                    .col(WebhookDeliveries::NotificationId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(Index::drop().if_exists().name("idx_webhook_deliveries_status").table(WebhookDeliveries::Table).to_owned())
            .await?;
        manager
            .drop_index(Index::drop().if_exists().name("idx_webhook_deliveries_sub").table(WebhookDeliveries::Table).to_owned())
            .await?;
        manager
            .drop_index(Index::drop().if_exists().name("idx_webhook_deliveries_notif").table(WebhookDeliveries::Table).to_owned())
            .await?;
        manager.drop_table(Table::drop().table(WebhookDeliveries::Table).if_exists().to_owned()).await
    }
}

#[derive(DeriveIden)]
enum WebhookDeliveries {
    Table,
    Id,
    SubscriptionId,
    NotificationId,
    EventType,
    ProjectKey,
    Payload,
    Status,
    ResponseCode,
    ResponseBody,
    Attempts,
    NextRetryAt,
    DeliveredAt,
    CreatedAt,
    UpdatedAt,
}
