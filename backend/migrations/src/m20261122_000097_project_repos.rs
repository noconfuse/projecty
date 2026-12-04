use sea_orm_migration::prelude::*;

/// 项目绑定的代码仓库元数据：一个项目一条，只存 `remote_url`（代码在哪）。
///
/// 这是外挂式关联方案的第一步（docs/plans/20261122-代码共享采用外挂式关联.md）：
/// 代码本体仍在员工本机与外部托管，本表只让「这个项目用哪个仓库」成为系统里的真值。
/// 不存默认分支 / 工作区路径 —— 两者都没有消费方，详见 entity 注释。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            CREATE TABLE IF NOT EXISTS project_repos (
                project_id  UUID PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
                remote_url  TEXT NOT NULL,
                created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )
            "#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP TABLE IF EXISTS project_repos").await?;
        Ok(())
    }
}
