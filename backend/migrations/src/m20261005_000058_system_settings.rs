use sea_orm_migration::prelude::*;

/// Kill Switch 单例表: 全局紧急切断保险丝。
/// 激活后所有写请求(POST/PATCH/DELETE)返回 503, 读不受影响。
/// 永远只存一行, id 固定为 'singleton'。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"CREATE TABLE system_settings (
                 id               varchar(20)  PRIMARY KEY DEFAULT 'singleton',
                 kill_switch_active  boolean      NOT NULL DEFAULT false,
                 kill_switch_reason  text         NULL,
                 kill_switch_by      uuid         NULL REFERENCES users(id),
                 kill_switch_at      timestamptz  NULL,
                 updated_at          timestamptz  NOT NULL DEFAULT CURRENT_TIMESTAMP
               )"#,
        )
        .await?;
        // 插入唯一一行
        db.execute_unprepared("INSERT INTO system_settings (id, kill_switch_active) VALUES ('singleton', false) ON CONFLICT DO NOTHING")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE system_settings").await?;
        Ok(())
    }
}
