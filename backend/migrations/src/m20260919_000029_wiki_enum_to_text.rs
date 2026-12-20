//! m20260919_000029_wiki_enum_to_text: 把 wikis/wiki_versions 里的 PostgreSQL ENUM 列改成 TEXT。
//! SeaORM 2.0 + sqlx 0.9 对 PostgreSQL 原生 ENUM 支持不完善,INSERT 时会把 String 按 text 发送,
//! Postgres 严格类型检查会报 "column X is of type wiki_scope but expression is of type text"。
//! 改为 TEXT + CHECK constraint,应用代码零改动。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
ALTER TABLE wikis ALTER COLUMN scope TYPE TEXT;
ALTER TABLE wikis ALTER COLUMN kind DROP DEFAULT;
ALTER TABLE wikis ALTER COLUMN kind TYPE TEXT;
ALTER TABLE wikis ALTER COLUMN kind SET DEFAULT 'markdown';
ALTER TABLE wikis ADD CONSTRAINT ck_wikis_scope CHECK (scope IN ('project','global'));
ALTER TABLE wikis ADD CONSTRAINT ck_wikis_kind CHECK (kind IN ('markdown','pdf'));
ALTER TABLE wiki_versions ALTER COLUMN kind DROP DEFAULT;
ALTER TABLE wiki_versions ALTER COLUMN kind TYPE TEXT;
ALTER TABLE wiki_versions ALTER COLUMN kind SET DEFAULT 'auto_snapshot';
ALTER TABLE wiki_versions ADD CONSTRAINT ck_wiki_versions_kind CHECK (kind IN ('auto_snapshot','milestone','rollback'));
DROP TYPE IF EXISTS wiki_scope;
DROP TYPE IF EXISTS wiki_kind;
DROP TYPE IF EXISTS wiki_version_kind;
"#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(
            r#"
CREATE TYPE wiki_scope AS ENUM ('project','global');
CREATE TYPE wiki_kind AS ENUM ('markdown','pdf');
CREATE TYPE wiki_version_kind AS ENUM ('auto_snapshot','milestone','rollback');
ALTER TABLE wikis DROP CONSTRAINT IF EXISTS ck_wikis_scope;
ALTER TABLE wikis DROP CONSTRAINT IF EXISTS ck_wikis_kind;
ALTER TABLE wiki_versions DROP CONSTRAINT IF EXISTS ck_wiki_versions_kind;
ALTER TABLE wikis ALTER COLUMN scope TYPE wiki_scope USING scope::wiki_scope;
ALTER TABLE wikis ALTER COLUMN kind TYPE wiki_kind USING kind::wiki_kind;
ALTER TABLE wiki_versions ALTER COLUMN kind TYPE wiki_version_kind USING kind::wiki_version_kind;
"#,
        )
        .await?;
        Ok(())
    }
}
