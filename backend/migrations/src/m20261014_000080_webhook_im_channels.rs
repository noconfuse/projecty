use sea_orm_migration::prelude::*;

/// Webhook 订阅接入 IM 群机器人（飞书 / 企业微信 / 钉钉）：
///
/// 1. 新增 `channel_type`（generic=原始 JSON 推送，feishu/wecom/dingtalk=对应平台机器人格式）。
///    worker 按它转换消息体、处理各平台加签、并按平台响应体（errcode/code）判定成败。
/// 2. `project_id`（单项目，NULL=全部）升级为 `project_ids`（JSONB 字符串数组，空数组=全部），
///    支撑「把关注的几个项目推进同一个群」。
///
/// 回填：存量 project_id 非空的订阅 → project_ids=[project_id]；channel_type 默认 generic（行为不变）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("ALTER TABLE webhook_subscriptions ADD COLUMN channel_type varchar(20) NOT NULL DEFAULT 'generic'")
            .await?;
        db.execute_unprepared("ALTER TABLE webhook_subscriptions ADD COLUMN project_ids jsonb NOT NULL DEFAULT '[]'").await?;

        // 存量单项目订阅 → 数组
        db.execute_unprepared("UPDATE webhook_subscriptions SET project_ids = jsonb_build_array(project_id::text) WHERE project_id IS NOT NULL")
            .await?;

        // 旧列与索引下线（项目匹配已改为内存侧判断，见 webhooks::worker）
        db.execute_unprepared("DROP INDEX IF EXISTS idx_webhook_subs_project").await?;
        db.execute_unprepared("ALTER TABLE webhook_subscriptions DROP COLUMN project_id").await?;

        db.execute_unprepared(
            r#"
            ALTER TABLE webhook_subscriptions
                ADD CONSTRAINT ws_channel_check
                CHECK (channel_type IN ('generic', 'feishu', 'wecom', 'dingtalk'))
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("ALTER TABLE webhook_subscriptions DROP CONSTRAINT ws_channel_check").await?;
        db.execute_unprepared("ALTER TABLE webhook_subscriptions ADD COLUMN project_id uuid").await?;
        // 数组首元素回填（多项目的降级为首个，可接受的回滚损耗）
        db.execute_unprepared("UPDATE webhook_subscriptions SET project_id = (project_ids->>0)::uuid WHERE jsonb_array_length(project_ids) > 0")
            .await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_webhook_subs_project ON webhook_subscriptions(project_id)")
            .await?;
        db.execute_unprepared("ALTER TABLE webhook_subscriptions DROP COLUMN project_ids").await?;
        db.execute_unprepared("ALTER TABLE webhook_subscriptions DROP COLUMN channel_type").await?;

        Ok(())
    }
}
