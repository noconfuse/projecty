//! m20260920_000033_drop_wikis_scope_id_fkey: 删除 wikis.scope_id → projects(id) 外键。
//! scope_id 现在是多态引用:scope='project' 指向 projects, scope='department' 指向 departments,
//! 单一外键无法表达,且项目删除走软删(deleted_at),CASCADE 从未生效。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("ALTER TABLE wikis DROP CONSTRAINT wikis_scope_id_fkey").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 仅在不存在 department 文档时可回滚
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE wikis ADD CONSTRAINT wikis_scope_id_fkey FOREIGN KEY (scope_id) REFERENCES projects(id) ON DELETE CASCADE")
            .await?;
        Ok(())
    }
}
