use sea_orm_migration::prelude::*;

/// 删除 storage 通用分片上传的两张表:对应 HTTP 路由面(/storage/uploads/*)已下线,
/// 无任何 insert 路径,表永远为空。任务附件分片走 attachment_upload_sessions/chunks,不受影响。
/// down 按 m20260920_000035 的建表定义原样恢复。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(StorageUploadChunks::Table).if_exists().to_owned()).await?;
        manager.drop_table(Table::drop().table(StorageUploadSessions::Table).if_exists().to_owned()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(StorageUploadSessions::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(StorageUploadSessions::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(StorageUploadSessions::Category).string_len(32).not_null())
                    .col(ColumnDef::new(StorageUploadSessions::UploaderId).uuid().not_null())
                    .col(ColumnDef::new(StorageUploadSessions::ClientFileKey).string_len(128).not_null())
                    .col(ColumnDef::new(StorageUploadSessions::FileName).string_len(200).not_null())
                    .col(ColumnDef::new(StorageUploadSessions::DeclaredMime).string_len(64).null())
                    .col(ColumnDef::new(StorageUploadSessions::TotalBytes).big_integer().not_null())
                    .col(ColumnDef::new(StorageUploadSessions::ChunkSize).big_integer().not_null())
                    .col(ColumnDef::new(StorageUploadSessions::Status).string_len(16).not_null())
                    .col(ColumnDef::new(StorageUploadSessions::FileId).uuid().null())
                    .col(ColumnDef::new(StorageUploadSessions::ClientSha256).string_len(64).null())
                    .col(ColumnDef::new(StorageUploadSessions::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(StorageUploadSessions::UpdatedAt).timestamp_with_time_zone().not_null())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_storage_upload_sessions_resume")
                    .table(StorageUploadSessions::Table)
                    .col(StorageUploadSessions::UploaderId)
                    .col(StorageUploadSessions::Category)
                    .col(StorageUploadSessions::ClientFileKey)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_storage_upload_sessions_updated")
                    .table(StorageUploadSessions::Table)
                    .col(StorageUploadSessions::UpdatedAt)
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(StorageUploadChunks::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(StorageUploadChunks::SessionId).uuid().not_null())
                    .col(ColumnDef::new(StorageUploadChunks::ChunkIndex).integer().not_null())
                    .col(ColumnDef::new(StorageUploadChunks::ReceivedAt).timestamp_with_time_zone().not_null())
                    .primary_key(Index::create().col(StorageUploadChunks::SessionId).col(StorageUploadChunks::ChunkIndex))
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum StorageUploadSessions {
    Table,
    Id,
    Category,
    UploaderId,
    ClientFileKey,
    FileName,
    DeclaredMime,
    TotalBytes,
    ChunkSize,
    Status,
    FileId,
    ClientSha256,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum StorageUploadChunks {
    Table,
    SessionId,
    ChunkIndex,
    ReceivedAt,
}
