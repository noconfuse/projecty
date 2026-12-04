use sea_orm_migration::prelude::*;

/// task_attachments 切换到通用存储层的数据回填(设计文档 11 §4.3):
/// 1) 每个 distinct sha256 建一行 storage_files(category=task_attachment,
///    storage_path 沿用平铺 object_key,文件物理位置不动);同内容多行只保留一份登记,冗余副本留盘不清理;
/// 2) sha256 已被 wiki 等其他 category 占用的撞库行不再插行,只补 ref_count;
/// 3) task_attachments.file_id 按 sha256 匹配回填(含已软删行,保持可追溯;ref_count 只计未删行)。
///
/// 幂等:重复执行时 file_id 非空行跳过,storage_files 靠 ON CONFLICT 去重。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        // 代表行选取:每个 sha256 优先未软删行,其次最早创建(其 object_key 作为 storage_path)。
        db.execute_unprepared(
            "INSERT INTO storage_files (id, storage_path, category, original_name, mime_type, byte_size, sha256, ref_count, uploaded_by, created_at, updated_at)
             SELECT gen_random_uuid(), p.object_key, 'task_attachment', p.file_name, p.mime_type, p.byte_size, p.sha256, c.alive_count::int, p.uploader_id, p.created_at, NOW()
             FROM (
                 SELECT DISTINCT ON (sha256) sha256, object_key, file_name, mime_type, byte_size, uploader_id, created_at
                 FROM task_attachments
                 ORDER BY sha256, (deleted_at IS NULL) DESC, created_at ASC
             ) p
             JOIN (
                 SELECT sha256, COUNT(*) FILTER (WHERE deleted_at IS NULL) AS alive_count
                 FROM task_attachments GROUP BY sha256
             ) c ON c.sha256 = p.sha256
             ON CONFLICT (sha256) DO NOTHING",
        )
        .await?;
        // 撞库行(sha256 已被其他 category 先行登记):补上 task_attachments 的引用计数。
        db.execute_unprepared(
            "UPDATE storage_files sf
             SET ref_count = sf.ref_count + c.alive_count::int, updated_at = NOW()
             FROM (
                 SELECT sha256, COUNT(*) FILTER (WHERE deleted_at IS NULL) AS alive_count
                 FROM task_attachments GROUP BY sha256
             ) c
             WHERE sf.sha256 = c.sha256 AND sf.category <> 'task_attachment' AND c.alive_count > 0",
        )
        .await?;
        // 回填 file_id(含已软删行;已软删行不影响 ref_count)。
        db.execute_unprepared(
            "UPDATE task_attachments t
             SET file_id = sf.id
             FROM storage_files sf
             WHERE t.sha256 = sf.sha256 AND t.file_id IS NULL",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("UPDATE task_attachments SET file_id = NULL").await?;
        db.execute_unprepared(
            "UPDATE storage_files sf
             SET ref_count = GREATEST(sf.ref_count - c.alive_count::int, 0), updated_at = NOW()
             FROM (
                 SELECT sha256, COUNT(*) FILTER (WHERE deleted_at IS NULL) AS alive_count
                 FROM task_attachments GROUP BY sha256
             ) c
             WHERE sf.sha256 = c.sha256 AND sf.category <> 'task_attachment'",
        )
        .await?;
        db.execute_unprepared("DELETE FROM storage_files WHERE category = 'task_attachment'").await?;
        Ok(())
    }
}
