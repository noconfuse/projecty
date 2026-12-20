use sea_orm_migration::prelude::*;

/// 交接单门槛（require_handover 流转规则）支持按任务类型收窄适用范围。
///
/// 背景：交接单的语义是「交付-验收」，feature/design 类任务是正经交付物，
/// 但 bug/chore/docs 进「评审中」也强制填「交付内容+评审结果」过重。
/// 项目现在可以在流转规则里勾选「适用类型」，只有命中类型的任务进/出评审才过门槛。
///
/// 新列 `task_types TEXT[]`：**NULL = 全部类型通配（与历史行为一致）**，存量规则行
/// 无需回填即保持原语义；非 NULL 时仅数组内类型的任务触发交接单门槛。
/// 该列只对 action='require_handover' 的规则行有意义，其余 action 一律保持 NULL。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE project_transition_rules ADD COLUMN IF NOT EXISTS task_types TEXT[]").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE project_transition_rules DROP COLUMN IF EXISTS task_types").await?;
        Ok(())
    }
}
