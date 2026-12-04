use sea_orm_migration::prelude::*;

/// 目录级授权(`wiki_folder_grants`):目录本身可以被授权给用户/部门,**目录下的文档继承它**。
///
/// 为什么另开一张表,而不是给 `wiki_grants` 加一列「目标类型」:
/// 两者外键指向不同的表(`wikis.id` vs `wiki_folders.id`)。合并成一张表后外键就建不了,
/// 只能靠应用层保证不串 —— 而「串了」的后果是权限判定读到别的对象的授权。
/// 分表之后两边各自有真外键,`ON DELETE CASCADE` 也能各自生效。
///
/// 列结构与 `wiki_grants` **逐列对齐**(grantee_type / grantee_id / perm / created_by /
/// created_at / revoked_at),这样两边的 CRUD 与判定逻辑可以对称地写、对称地读。
///
/// 唯一索引带 `WHERE revoked_at IS NULL`:同一 (目录, 受权对象) 同时只有一条活跃授权
/// (重复授权是原地改档,见 `folders::add_grant`);历史行留着,审计要能追溯。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"CREATE TABLE wiki_folder_grants (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    folder_id UUID NOT NULL REFERENCES wiki_folders(id) ON DELETE CASCADE,
    grantee_type TEXT NOT NULL CHECK (grantee_type IN ('user', 'department')),
    grantee_id UUID NOT NULL,
    perm TEXT NOT NULL CHECK (perm IN ('read', 'write')),
    created_by UUID NOT NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ
);
CREATE INDEX idx_wiki_folder_grants_folder_active ON wiki_folder_grants(folder_id) WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX idx_wiki_folder_grants_unique_active ON wiki_folder_grants(folder_id, grantee_type, grantee_id) WHERE revoked_at IS NULL;"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE IF EXISTS wiki_folder_grants CASCADE").await?;
        Ok(())
    }
}
