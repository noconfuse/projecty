//! m20260920_000034_wiki_versions_markdown: wiki_versions 增加 markdown_snapshot 原文列。
//! ast_snapshot 是有损派生视图(链接/图片/行内格式在 parse_markdown 中被丢弃),
//! 回滚与版本预览经 ast_to_markdown 重建会把附件链接等降级为纯文本。
//! 快照时同时保存 markdown 原文, 回滚/预览优先使用原文; 旧快照该列为空串, 走旧逻辑兼容。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
ALTER TABLE wiki_versions ADD COLUMN markdown_snapshot TEXT NOT NULL DEFAULT '';
"#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
ALTER TABLE wiki_versions DROP COLUMN markdown_snapshot;
"#,
        )
        .await?;
        Ok(())
    }
}
