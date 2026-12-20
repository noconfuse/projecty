use sea_orm::{ConnectionTrait, DbErr};
use sea_orm_migration::prelude::*;

/// 清理 Argon2 格式的历史 API Key。
///
/// API Key 是 256 位随机串，校验已从 Argon2 改为 SHA-256（见 `api_keys_service.rs`）：
/// 存量 `$argon2...` hash 反推不出 SHA-256，也没有兼容价值（项目尚无真实用户）。
///
/// ⚠️ `pending_changes.api_key_id` 有外键指向 api_keys，直接 DELETE 会被约束拦下
/// （2026-11-22 用户本机真库迁移实测报错）。所以先把引用老 key 的审批单解绑
/// （`api_key_id = NULL`），**保留审批单本身**——审批历史是业务数据，不该随 Key 一起清掉；
/// 解绑后该单重放时只是没有 key_id 可追溯，不影响批准流程。
///
/// 只匹配 PHC 前缀，不碰已是 SHA-256 的 Key。
#[derive(DeriveMigrationName)]
pub struct Migration;

/// 抽成公开函数，供 migration 与真库回归测试共用同一份清理逻辑。
pub async fn cleanup_legacy_argon2_keys<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    db.execute_unprepared(
        "UPDATE pending_changes SET api_key_id = NULL WHERE api_key_id IN (SELECT id FROM api_keys WHERE key_hash LIKE '$argon2%')",
    )
    .await?;
    db.execute_unprepared("DELETE FROM api_keys WHERE key_hash LIKE '$argon2%'").await?;
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        cleanup_legacy_argon2_keys(manager.get_connection()).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // 被删的 Key 不可恢复，回滚不重建；需要时重新签发一把即可。
        Ok(())
    }
}
