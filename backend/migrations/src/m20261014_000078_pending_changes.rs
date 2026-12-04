use sea_orm_migration::prelude::*;

/// L2 高危变更带外审批（仅无人值守场景）：
///
/// 背景：Agent 持 API Key 无人值守跑批时，可能因场外原因需要改他人任务的
/// 负责人 / 截止时间 / 预估工时。这类变更直接影响人的安排，不能放任 Agent
/// 直接落库 —— 需要「先挂单，人审过才生效」的 human-in-the-loop。
///
/// 本迁移做两件事：
/// 1. `api_keys.require_approval_for_high_risk` —— per-Key 开关（L3 的作用域机制
///    并入 L2）：只有显式开启的 Key 走审批闸；web 端与未开启的 Key 完全不受影响。
/// 2. `pending_changes` 表 —— 审批单：被闸住的 update 不落库，原样载荷 +
///    可读变更明细（与 L1 回执同套 humanize 规则）存单，审批人 web 上批准后
///    以原请求人身份重放载荷生效。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS require_approval_for_high_risk BOOLEAN NOT NULL DEFAULT FALSE")
            .await?;
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS pending_changes (
                id UUID PRIMARY KEY,
                change_type TEXT NOT NULL,
                task_id UUID NOT NULL REFERENCES tasks(id),
                project_id UUID NOT NULL REFERENCES projects(id),
                requester_user_id UUID NOT NULL REFERENCES users(id),
                api_key_id UUID REFERENCES api_keys(id),
                request_source TEXT NOT NULL,
                payload JSONB NOT NULL,
                readable_items JSONB NOT NULL,
                risk_fields JSONB NOT NULL,
                task_updated_at TIMESTAMPTZ NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                resolver_user_id UUID REFERENCES users(id),
                resolved_at TIMESTAMPTZ,
                resolution_note TEXT,
                expires_at TIMESTAMPTZ NOT NULL,
                created_at TIMESTAMPTZ NOT NULL DEFAULT now()
            )",
        )
        .await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_pending_changes_status ON pending_changes (status, created_at DESC)")
            .await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_pending_changes_project ON pending_changes (project_id, status)")
            .await?;
        db.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_pending_changes_requester ON pending_changes (requester_user_id, status)")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP TABLE IF EXISTS pending_changes").await?;
        db.execute_unprepared("ALTER TABLE api_keys DROP COLUMN IF EXISTS require_approval_for_high_risk").await?;
        Ok(())
    }
}
