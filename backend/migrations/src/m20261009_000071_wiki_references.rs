use sea_orm_migration::prelude::*;

/// 文档引用（docs/15 §8「文档 ↔ 文档 反向链接」的**输入侧**）。
///
/// 为什么必须落表、不能靠扫正文：`wikis` 只存 `content_ast` 与 `search_vector`，而
/// `ast::parse_markdown` **只收 `Event::Text`**（`Tag::Link` 的 href 被整个丢掉）
/// ⇒ 库里根本没有链接地址。唯一能拿到链接的地方是**保存那一刻的 markdown**，
/// 所以保存时解析、落这张表。
///
/// - `kind='wiki'`：正文里的一条 `/wiki/<uuid>` 链接，`target_id` = 目标文档；
/// - `kind='task'`：正文里的一个任务 key（如 `ALT6-12`），`target_key` = 该 key。
///
/// ⚠️ 每次保存**整篇重建**（先删后插），所以没有需要维护的 `updated_at` 之类。
/// ⚠️ `target_id` **不加外键**：目标文档可能已被软删（`deleted_at`），软删期间反链该消失
/// 由查询侧过滤，而不是让外键把插入打回去。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            CREATE TABLE wiki_references (
                id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
                source_wiki_id  UUID NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
                kind            TEXT NOT NULL,
                target_id       UUID,
                target_key      TEXT,
                created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
            )
            "#,
        )
        .await?;

        // 反链面板唯一的查询形状：按目标文档反查
        db.execute_unprepared("CREATE INDEX idx_wiki_references_target ON wiki_references(target_id)").await?;
        // 保存时先删后插（按 source 整篇重建）
        db.execute_unprepared("CREATE INDEX idx_wiki_references_source ON wiki_references(source_wiki_id)").await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE IF EXISTS wiki_references").await?;
        Ok(())
    }
}
