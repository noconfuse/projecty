use sea_orm_migration::prelude::*;

/// 邀请链接自助注册：任何登录成员都能生成邀请链接（7 天有效、不限使用次数），
/// 拿到链接的人在公开注册页自助建号（固定 user 角色、自己设密码）。
///
/// token 明文存储：它是「拿到就能用」的分享凭证（同网盘分享链接语义），
/// 有效性完全由 revoked_at / expires_at 两列控制；token 列加唯一约束防碰撞。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"CREATE TABLE invite_links (
                     id         uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
                     token      text        NOT NULL UNIQUE,
                     label      text,
                     created_by uuid        NOT NULL REFERENCES users(id),
                     expires_at timestamptz NOT NULL,
                     use_count  integer     NOT NULL DEFAULT 0,
                     revoked_at timestamptz,
                     created_at timestamptz NOT NULL DEFAULT now()
                   )"#,
            )
            .await?;

        // 「我创建的邀请列表」是普通成员的默认视图，按创建者过滤是热路径。
        manager
            .get_connection()
            .execute_unprepared("CREATE INDEX idx_invite_links_created_by ON invite_links(created_by)")
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE invite_links").await?;
        Ok(())
    }
}
