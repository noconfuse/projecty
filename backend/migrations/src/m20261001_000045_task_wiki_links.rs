use sea_orm_migration::prelude::*;

/// 任务-文档关联表 (docs/15 一期)。
/// 只关联项目级文档 (wikis.scope='project' AND wikis.scope_id=task.project_id),
/// 同项目约束在应用层校验。任务或文档删除时级联清理关联行。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            r#"
            CREATE TABLE task_wiki_links (
                id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
                task_id     UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                wiki_id     UUID NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
                created_by  UUID NOT NULL REFERENCES users(id),
                created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
                UNIQUE (task_id, wiki_id)
            )
            "#,
        )
        .await?;

        // 文档变更 fan-out 时按 wiki_id 反查关联任务
        db.execute_unprepared("CREATE INDEX idx_task_wiki_links_wiki ON task_wiki_links(wiki_id)").await?;

        // 任务详情页列出关联文档
        db.execute_unprepared("CREATE INDEX idx_task_wiki_links_task ON task_wiki_links(task_id)").await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP TABLE IF EXISTS task_wiki_links").await?;
        Ok(())
    }
}
