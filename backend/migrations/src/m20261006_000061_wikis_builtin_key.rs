use sea_orm_migration::prelude::*;

/// 内置文档标记：`builtin_key` 非空 = 由二进制播种的内置内容（当前只有「产品使用手册」）。
///
/// 为什么要单独一列，而不是靠「固定目录 + 固定标题」认：
/// 用户可以把文档改名、挪目录，靠名字认内置文档必然失效 ——
/// 而认不出来的后果是**升级时重建不了它**（手册停在旧版）或**误重建用户的文档**。
///
/// 唯一索引：一个 key 只对应一篇文档。Postgres 的唯一索引允许多个 NULL，
/// 所以「绝大多数文档没有 builtin_key」这件事不受影响。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE wikis ADD COLUMN IF NOT EXISTS builtin_key varchar(64) NULL").await?;
        db.execute_unprepared("CREATE UNIQUE INDEX IF NOT EXISTS wikis_builtin_key_uniq ON wikis (builtin_key)").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP INDEX IF EXISTS wikis_builtin_key_uniq").await?;
        db.execute_unprepared("ALTER TABLE wikis DROP COLUMN IF EXISTS builtin_key").await?;
        Ok(())
    }
}
