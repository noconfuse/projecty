//! m20260919_000030_wiki_tsvector_to_text: 把 wikis.search_vector (tsvector) 改成 TEXT。
//! SeaORM 对 PostgreSQL tsvector 没有原生映射,INSERT String 会触发类型错误。
//! 改为 TEXT,应用层存纯文本;需要 GIN 全文搜索时再用 pg_trgm 或新迁移加表达式索引。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
DROP INDEX IF EXISTS idx_wikis_search;
ALTER TABLE wikis ALTER COLUMN search_vector TYPE TEXT;
"#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
ALTER TABLE wikis ALTER COLUMN search_vector TYPE tsvector USING to_tsvector('simple', COALESCE(search_vector,''));
CREATE INDEX idx_wikis_search ON wikis USING gin (search_vector);
"#,
        )
        .await?;
        Ok(())
    }
}
