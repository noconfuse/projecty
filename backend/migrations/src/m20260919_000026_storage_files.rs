use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(StorageFiles::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(StorageFiles::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(StorageFiles::StoragePath).text().not_null())
                    .col(ColumnDef::new(StorageFiles::Category).string_len(32).not_null())
                    .col(ColumnDef::new(StorageFiles::OriginalName).text().not_null())
                    .col(ColumnDef::new(StorageFiles::MimeType).string_len(100).not_null())
                    .col(ColumnDef::new(StorageFiles::ByteSize).big_integer().not_null())
                    .col(ColumnDef::new(StorageFiles::Sha256).string_len(64).not_null())
                    .col(ColumnDef::new(StorageFiles::RefCount).integer().not_null().default(0))
                    .col(ColumnDef::new(StorageFiles::UploadedBy).uuid())
                    .col(
                        ColumnDef::new(StorageFiles::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(SimpleExpr::Custom("NOW()".into())),
                    )
                    .col(
                        ColumnDef::new(StorageFiles::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(SimpleExpr::Custom("NOW()".into())),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("uq_storage_files_path")
                    .table(StorageFiles::Table)
                    .col(StorageFiles::StoragePath)
                    .unique()
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(Index::create().name("uq_storage_files_sha256").table(StorageFiles::Table).col(StorageFiles::Sha256).unique().to_owned())
            .await?;
        manager
            .create_index(Index::create().name("idx_storage_files_category").table(StorageFiles::Table).col(StorageFiles::Category).to_owned())
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(StorageFiles::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum StorageFiles {
    Table,
    Id,
    StoragePath,
    Category,
    OriginalName,
    MimeType,
    ByteSize,
    Sha256,
    RefCount,
    UploadedBy,
    CreatedAt,
    UpdatedAt,
}
