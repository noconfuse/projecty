use sea_orm_migration::prelude::*;

/// users 增加 must_change_password（首登强制改密标记）。
/// 管理员创建账号 / 重置密码时置 true，本人改密成功后清除；
/// 标记随登录/续期写进 JWT claims，命中的会话只放行查本人资料与改密两条路径。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE users ADD COLUMN must_change_password BOOLEAN NOT NULL DEFAULT FALSE").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared("ALTER TABLE users DROP COLUMN must_change_password").await?;
        Ok(())
    }
}
