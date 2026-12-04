//! m20260920_000032_wiki_department_scope: 知识库支持部门文档。
//! - scope 增加 'department'(scope_id=部门 id):归属部门成员可写,祖先部门成员(递归)可读,兄弟部门不可见
//! - 新增 visibility 列(仅 global 个人文档有意义):private 仅创建者 / public 全员可读

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
ALTER TABLE wikis DROP CONSTRAINT ck_wikis_scope;
ALTER TABLE wikis ADD CONSTRAINT ck_wikis_scope CHECK (scope IN ('project','global','department'));
ALTER TABLE wikis ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private';
ALTER TABLE wikis ADD CONSTRAINT ck_wikis_visibility CHECK (visibility IN ('private','public'));
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
ALTER TABLE wikis DROP CONSTRAINT ck_wikis_visibility;
ALTER TABLE wikis DROP COLUMN visibility;
ALTER TABLE wikis DROP CONSTRAINT ck_wikis_scope;
ALTER TABLE wikis ADD CONSTRAINT ck_wikis_scope CHECK (scope IN ('project','global'));
"#,
            )
            .await?;
        Ok(())
    }
}
