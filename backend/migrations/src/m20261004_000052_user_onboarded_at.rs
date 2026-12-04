use sea_orm_migration::prelude::*;

/// users 增加 onboarded_at（新手引导完成时间）。
/// 为空表示尚未完成/跳过引导,前端据此决定是否为成员展示悬浮导览;
/// 完成或跳过导览时由 POST /me/onboarding/done 写入当前时间,幂等。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE users ADD COLUMN onboarded_at TIMESTAMPTZ").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE users DROP COLUMN onboarded_at").await?;
        Ok(())
    }
}
