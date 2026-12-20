use sea_orm_migration::prelude::*;

/// 交接单可配置化：把「进出评审中必须填交接单」从硬编码改为流转规则驱动的存在性开关。
///
/// 新增 action='require_handover'（先放宽 ptr_action_check 约束）。
/// 该 action 不参与 allow/block 的优先级竞争（应用层 resolve 查询已排除），
/// 仅由 tasks 模块的 handover_gate_required 做存在性查询：
///   (to_category='review')   命中 → 进评审中查「交付内容」已填
///   (from_category='review') 命中 → 出评审中查「评审结果」已填
///
/// 回填：为每个存量项目物化通配两条（所有人进出都查），与硬编码时代行为逐字节一致。
/// 用 WHERE NOT EXISTS 防重（五维度 UNIQUE 对含 NULL 的行不防冲突，ON CONFLICT 无效）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        // 放宽 action 枚举：allow / block / require_approval / require_handover
        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT ptr_action_check").await?;
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_action_check
                CHECK (action IN ('allow', 'block', 'require_approval', 'require_handover'))
            "#,
        )
        .await?;

        // 回填默认交接单规则（进：* → review；出：review → *）
        db.execute_unprepared(
            r#"
            INSERT INTO project_transition_rules(project_id, from_category, to_category, project_role, task_relation, action, priority)
            SELECT p.id, NULL, 'review', NULL, NULL, 'require_handover', 0 FROM projects p
            WHERE NOT EXISTS (
                SELECT 1 FROM project_transition_rules r
                WHERE r.project_id = p.id
                  AND r.from_category IS NULL AND r.to_category = 'review'
                  AND r.project_role IS NULL AND r.task_relation IS NULL
                  AND r.action = 'require_handover'
            )
            "#,
        )
        .await?;

        db.execute_unprepared(
            r#"
            INSERT INTO project_transition_rules(project_id, from_category, to_category, project_role, task_relation, action, priority)
            SELECT p.id, 'review', NULL, NULL, NULL, 'require_handover', 0 FROM projects p
            WHERE NOT EXISTS (
                SELECT 1 FROM project_transition_rules r
                WHERE r.project_id = p.id
                  AND r.from_category = 'review' AND r.to_category IS NULL
                  AND r.project_role IS NULL AND r.task_relation IS NULL
                  AND r.action = 'require_handover'
            )
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("DELETE FROM project_transition_rules WHERE action = 'require_handover'").await?;

        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT ptr_action_check").await?;
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_action_check
                CHECK (action IN ('allow', 'block', 'require_approval'))
            "#,
        )
        .await?;

        Ok(())
    }
}
