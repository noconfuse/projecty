use sea_orm_migration::prelude::*;

/// 文档版本「里程碑」更名「书签」。
///
/// `wiki_versions.kind` 是 text 列(src 枚举早已拆掉,m20260919_000029)：
/// 语义值 `milestone` 与项目里程碑(milestones 表)撞名易误解,统一改成 `bookmark`。
/// 存量数据回填 + 重建 CHECK 约束(m000029 留下的 ck_wiki_versions_kind 只认旧三值,
/// 不改它,新代码写 kind='bookmark' 会被拒)。审计日志(operation_logs.action=version_milestone)
/// 是哈希链,不可变更,不动。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE wiki_versions DROP CONSTRAINT IF EXISTS ck_wiki_versions_kind").await?;
        db.execute_unprepared("UPDATE wiki_versions SET kind = 'bookmark' WHERE kind = 'milestone'").await?;
        db.execute_unprepared("ALTER TABLE wiki_versions ADD CONSTRAINT ck_wiki_versions_kind CHECK (kind IN ('auto_snapshot','bookmark','rollback'))")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE wiki_versions DROP CONSTRAINT IF EXISTS ck_wiki_versions_kind").await?;
        db.execute_unprepared("UPDATE wiki_versions SET kind = 'milestone' WHERE kind = 'bookmark'").await?;
        db.execute_unprepared("ALTER TABLE wiki_versions ADD CONSTRAINT ck_wiki_versions_kind CHECK (kind IN ('auto_snapshot','milestone','rollback'))")
            .await?;
        Ok(())
    }
}
