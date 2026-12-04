use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"CREATE TABLE wiki_grants (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    wiki_id UUID NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
    grantee_type TEXT NOT NULL CHECK (grantee_type IN ('user', 'department')),
    grantee_id UUID NOT NULL,
    perm TEXT NOT NULL CHECK (perm IN ('read', 'write')),
    created_by UUID NOT NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ
);
CREATE INDEX idx_wiki_grants_wiki_active ON wiki_grants(wiki_id) WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX idx_wiki_grants_unique_active ON wiki_grants(wiki_id, grantee_type, grantee_id) WHERE revoked_at IS NULL;"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE IF EXISTS wiki_grants CASCADE").await?;
        Ok(())
    }
}
