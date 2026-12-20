use sea_orm_migration::prelude::*;

/// 通用存储层分片上传:会话表 + 分片回执表(复合主键)。
/// 与 attachment_upload_sessions 同构,但 task_id 泛化为 category,attachment_id 泛化为 file_id,
/// 供 wiki 附件等非任务业务直接走 storage 层上传。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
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

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(StorageUploadChunks::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(StorageUploadSessions::Table).to_owned()).await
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
