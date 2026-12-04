use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();

        // wiki_folders: 文档目录/分类,权限与其 scope 一致
        //   scope='global'     → 个人目录(created_by 用户可管理,visibility 继承目录里的文档)
        //   scope='department' → 部门目录(scope_id 填部门 id,本部门可编辑,上级部门可读)
        //   scope='project'    → 项目目录(scope_id 填项目 id,项目成员可编辑)
        // 目录本身不嵌套,扁平一层;目录是纯容器,删除不 cascade 删除里面的文档
        conn.execute_unprepared(
            r#"CREATE TABLE wiki_folders (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name VARCHAR(255) NOT NULL,
    scope VARCHAR(32) NOT NULL,
    scope_id UUID,
    created_by UUID NOT NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (scope, scope_id, name)
);
CREATE INDEX idx_wiki_folders_scope ON wiki_folders(scope, scope_id);"#,
        )
        .await?;

        // wikis 表加 folder_id,允许 NULL (未分类)
        // 不强制外键 cascade:删除目录时把 wikis.folder_id 置 NULL 即可
        conn.execute_unprepared(r#"ALTER TABLE wikis ADD COLUMN folder_id UUID;"#).await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE wikis DROP COLUMN IF EXISTS folder_id").await?;
        conn.execute_unprepared("DROP TABLE IF EXISTS wiki_folders CASCADE").await?;
        Ok(())
    }
}
