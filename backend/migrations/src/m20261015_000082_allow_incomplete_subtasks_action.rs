use sea_orm_migration::prelude::*;

/// 子任务门槛可配置化：把「主任务进评审中必须子任务全完成」从硬编码改为流转规则驱动的存在性开关。
///
/// 新增 action='allow_incomplete_subtasks'（先放宽 ptr_action_check 约束）。
/// 该 action 不参与 allow/block 的优先级竞争（应用层 resolve 查询已排除），
/// 仅由 tasks 模块的 subtask_gate_exempt 做存在性查询：
///   (to_category='review') 命中 → 主任务进评审中跳过「子任务全完成」检查
///
/// 不回填：默认不开 = 门槛启用，与硬编码时代行为一致；项目需要时到「设置 → 流转规则」勾选，
/// 由 apply_matrix_policy 物化规则行。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        // 放宽 action 枚举：allow / block / require_approval / require_handover / allow_incomplete_subtasks
        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT ptr_action_check").await?;
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_action_check
                CHECK (action IN ('allow', 'block', 'require_approval', 'require_handover', 'allow_incomplete_subtasks'))
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("DELETE FROM project_transition_rules WHERE action = 'allow_incomplete_subtasks'").await?;

        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT ptr_action_check").await?;
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_action_check
                CHECK (action IN ('allow', 'block', 'require_approval', 'require_handover'))
            "#,
        )
        .await?;

        Ok(())
    }
}
