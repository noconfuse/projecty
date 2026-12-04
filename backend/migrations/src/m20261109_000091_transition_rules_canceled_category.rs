use sea_orm_migration::prelude::*;

/// 放宽 project_transition_rules 的状态类别 CHECK 约束，补上 `canceled`。
///
/// 背景：docs/03 定义 category ∈ {todo, active, review, done, canceled}，且
/// project_statuses.category 本身没有 CHECK 约束（项目可加「已取消」看板列）。
/// 但 m20261001_000044_transition_rules_checks 建约束时只写了前四个值：
/// 一旦项目含 canceled 列，设置页保存流转策略会物化 to_category='canceled' 的规则，
/// 撞 ptr_to_category_check → DbErr → 500「状态流转规则服务暂时不可用」。
/// 此类不同步（新增状态类别但忘记放宽规则表约束）不应让保存整体失败，
/// 故这里把两端类别约束与 docs/03 的五个类别对齐。
#[derive(DeriveMigrationName)]
pub struct Migration;

const CATEGORIES_WITH_CANCELED: &str = "'todo', 'active', 'review', 'done', 'canceled'";
const CATEGORIES_LEGACY: &str = "'todo', 'active', 'review', 'done'";

async fn replace_category_checks(manager: &SchemaManager<'_>, allowed: &str) -> Result<(), DbErr> {
    let db = manager.get_connection();
    // 列与约束名均来自下面的固定数组，不接受外部输入。
    for column in ["from_category", "to_category"] {
        db.execute_unprepared(&format!(
            "ALTER TABLE project_transition_rules DROP CONSTRAINT IF EXISTS ptr_{column}_check"
        ))
        .await?;
        db.execute_unprepared(&format!(
            "ALTER TABLE project_transition_rules ADD CONSTRAINT ptr_{column}_check CHECK ({column} IS NULL OR {column} IN ({allowed}))"
        ))
        .await?;
    }
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        replace_category_checks(manager, CATEGORIES_WITH_CANCELED).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 旧约束不接受 canceled，先清掉含该类别的规则行，否则 ADD CONSTRAINT 会失败。
        manager
            .get_connection()
            .execute_unprepared(
                "DELETE FROM project_transition_rules WHERE from_category = 'canceled' OR to_category = 'canceled'",
            )
            .await?;
        replace_category_checks(manager, CATEGORIES_LEGACY).await
    }
}
