use sea_orm_migration::prelude::*;

/// users 增加 onboarding_state（引导进度状态，JSONB）。
/// 前端各引导组件（管理员搭建清单、成员/项目/设置页导览）的完成、跳过、折叠等
/// 细粒度状态统一存这里，换设备不重播；PATCH /me/onboarding 浅合并写入,
/// POST /me/onboarding/reset 清空并把 onboarded_at 置回 NULL 以重播。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE users ADD COLUMN onboarding_state JSONB NOT NULL DEFAULT '{}'::jsonb").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE users DROP COLUMN onboarding_state").await?;
        Ok(())
    }
}
