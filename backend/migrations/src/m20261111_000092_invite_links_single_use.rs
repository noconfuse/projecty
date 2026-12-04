use sea_orm_migration::prelude::*;

/// 邀请链接由「不限次数 + 7 天」收紧为「默认一次性」。
///
/// 背景：原实现 `use_count` 只计数、不参与有效性判定（见 service.rs「不限使用次数，只记数」），
/// 一条链接在 7 天内等于无限开号权，且创建/消费都不写审计。与产品原则「可审计优于可信任」
/// 冲突，故补三列：
/// - `max_uses`：名额，默认 1（一次性）；批量入职时可显式开到 50；
/// - `consumed_at`：名额用尽的时刻，一次性链接即被使用的时刻；
/// - `last_consumed_by`：最后一个用掉名额的人，便于倒查是谁注册进来的。
///
/// 存量迁移：统一收紧为 `max_uses = 1`。已经用过的链接（use_count >= 1）立即失效，
/// 这是收紧的本意；未用过的链接保留一次机会，不需要重新生成。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TABLE invite_links ADD COLUMN IF NOT EXISTS max_uses INTEGER NOT NULL DEFAULT 1",
        )
        .await?;
        db.execute_unprepared(
            "ALTER TABLE invite_links ADD CONSTRAINT invite_links_max_uses_check CHECK (max_uses >= 1)",
        )
        .await?;
        db.execute_unprepared("ALTER TABLE invite_links ADD COLUMN IF NOT EXISTS consumed_at TIMESTAMPTZ")
            .await?;
        db.execute_unprepared(
            "ALTER TABLE invite_links ADD COLUMN IF NOT EXISTS last_consumed_by UUID REFERENCES users(id) ON DELETE SET NULL",
        )
        .await?;
        // 存量一律收紧；已用过的链接立刻失效（is_usable 判 use_count < max_uses）。
        db.execute_unprepared("UPDATE invite_links SET max_uses = 1 WHERE max_uses <> 1")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE invite_links DROP CONSTRAINT IF EXISTS invite_links_max_uses_check")
            .await?;
        db.execute_unprepared("ALTER TABLE invite_links DROP COLUMN IF EXISTS last_consumed_by")
            .await?;
        db.execute_unprepared("ALTER TABLE invite_links DROP COLUMN IF EXISTS consumed_at")
            .await?;
        db.execute_unprepared("ALTER TABLE invite_links DROP COLUMN IF EXISTS max_uses")
            .await?;
        Ok(())
    }
}
