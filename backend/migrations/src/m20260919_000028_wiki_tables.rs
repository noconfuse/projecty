use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();

        // wikis 主表
        conn.execute_unprepared(
            r#"CREATE TYPE wiki_scope AS ENUM ('project', 'global');
CREATE TYPE wiki_kind AS ENUM ('markdown', 'pdf');
CREATE TABLE wikis (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    scope wiki_scope NOT NULL,
    scope_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    kind wiki_kind NOT NULL DEFAULT 'markdown',
    title VARCHAR(255) NOT NULL,
    slug VARCHAR(100),
    content_ast JSONB,
    search_vector tsvector,
    version INTEGER NOT NULL DEFAULT 1,
    last_modified_by UUID REFERENCES users(id),
    last_modified_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID NOT NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ
);
CREATE INDEX idx_wikis_scope ON wikis(scope, scope_id);
CREATE INDEX idx_wikis_modified ON wikis(last_modified_at DESC);
CREATE INDEX idx_wikis_search ON wikis USING gin (search_vector);"#,
        )
        .await?;

        // wiki_crdt 真源表
        conn.execute_unprepared(
            r#"CREATE TABLE wiki_crdt (
    wiki_id UUID PRIMARY KEY REFERENCES wikis(id) ON DELETE CASCADE,
    crdt_state BYTEA NOT NULL,
    state_vector BYTEA NOT NULL,
    update_count BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);"#,
        )
        .await?;

        // wiki_versions 版本链表
        conn.execute_unprepared(
            r#"CREATE TYPE wiki_version_kind AS ENUM ('auto_snapshot', 'milestone', 'rollback');
CREATE TABLE wiki_versions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    wiki_id UUID NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
    version_number BIGINT NOT NULL,
    kind wiki_version_kind NOT NULL DEFAULT 'auto_snapshot',
    ast_snapshot JSONB NOT NULL,
    commit_message TEXT,
    created_by UUID NOT NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (wiki_id, version_number)
);
CREATE INDEX idx_wiki_versions_wiki ON wiki_versions(wiki_id, version_number DESC);"#,
        )
        .await?;

        // wiki_file_refs 文档与存储文件关联表
        conn.execute_unprepared(
            r#"CREATE TABLE wiki_file_refs (
    wiki_id UUID NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
    file_id UUID NOT NULL REFERENCES storage_files(id) ON DELETE CASCADE,
    PRIMARY KEY (wiki_id, file_id)
);"#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("DROP TABLE IF EXISTS wiki_file_refs CASCADE").await?;
        conn.execute_unprepared("DROP TABLE IF EXISTS wiki_versions CASCADE").await?;
        conn.execute_unprepared("DROP TYPE IF EXISTS wiki_version_kind").await?;
        conn.execute_unprepared("DROP TABLE IF EXISTS wiki_crdt CASCADE").await?;
        conn.execute_unprepared("DROP TABLE IF EXISTS wikis CASCADE").await?;
        conn.execute_unprepared("DROP TYPE IF EXISTS wiki_kind").await?;
        conn.execute_unprepared("DROP TYPE IF EXISTS wiki_scope").await?;
        Ok(())
    }
}
