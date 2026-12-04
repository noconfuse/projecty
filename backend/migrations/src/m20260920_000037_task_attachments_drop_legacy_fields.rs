use sea_orm_migration::prelude::*;

/// task_attachments 遗留字段清理(设计文档 11 §4.3 的收尾):
/// mime_type/byte_size/sha256 已由 storage_files 承载,删除这三列;
/// file_id 回填后已无空值(000036),收紧为 NOT NULL,任务附件成为纯关联表。
/// object_key 保留:它是公开下载 URL /attachments/{object_key}/content 的访问凭证(表上有唯一约束)。
/// down 经 file_id JOIN storage_files 无损还原三列(file_id 有外键,必能命中)。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE task_attachments DROP COLUMN mime_type, DROP COLUMN byte_size, DROP COLUMN sha256")
            .await?;
        db.execute_unprepared("ALTER TABLE task_attachments ALTER COLUMN file_id SET NOT NULL").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE task_attachments ADD COLUMN mime_type VARCHAR(64), ADD COLUMN byte_size BIGINT, ADD COLUMN sha256 VARCHAR(64)")
            .await?;
        db.execute_unprepared(
            "UPDATE task_attachments t SET mime_type = sf.mime_type, byte_size = sf.byte_size, sha256 = sf.sha256
             FROM storage_files sf WHERE t.file_id = sf.id",
        )
        .await?;
        db.execute_unprepared("ALTER TABLE task_attachments ALTER COLUMN mime_type SET NOT NULL, ALTER COLUMN byte_size SET NOT NULL")
            .await?;
        db.execute_unprepared("ALTER TABLE task_attachments ALTER COLUMN file_id DROP NOT NULL").await?;
        Ok(())
    }
}
