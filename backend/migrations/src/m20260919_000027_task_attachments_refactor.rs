use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(Table::alter().table(TaskAttachments::Table).add_column(ColumnDef::new(TaskAttachments::FileId).uuid()).to_owned())
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE task_attachments ADD CONSTRAINT fk_task_attachments_file_id FOREIGN KEY (file_id) REFERENCES storage_files(id) ON DELETE NO ACTION ON UPDATE NO ACTION")
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_task_attachments_file_id")
                    .table(TaskAttachments::Table)
                    .col(TaskAttachments::FileId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_index(Index::drop().name("idx_task_attachments_file_id").to_owned()).await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE task_attachments DROP CONSTRAINT fk_task_attachments_file_id")
            .await?;
        manager.alter_table(Table::alter().table(TaskAttachments::Table).drop_column(TaskAttachments::FileId).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum TaskAttachments {
    Table,
    FileId,
}
