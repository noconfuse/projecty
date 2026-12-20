use sea_orm_migration::prelude::*;

/// `api_keys` 补 `key_enc`（可回显明文）：
///
/// 原设计只存 Argon2 哈希 + 前缀，**明文只在创建时显示一次**（`POST /me/api-keys`
/// 的响应体）。这满足「防泄」但太僵 —— 用户在别的机器 / 别的时间要用这把 Key 时
/// 没有第二次拿明文的机会。
///
/// 本迁移加一列存**可逆加密**的明文（AES-256-GCM，密钥由 `JWT_SECRET` 派生）：
/// - 验证仍走 `key_hash`（Argon2），加密列只用于「回显给本人」，不影响鉴权；
/// - `key_enc IS NULL` = 升级前创建的旧 Key —— 无明文可回显（前端对这类隐藏查看按钮）；
/// - 删除迁移会把这一列也删掉。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS key_enc TEXT").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE api_keys DROP COLUMN IF EXISTS key_enc").await?;
        Ok(())
    }
}
