use sea_orm_migration::prelude::*;

/// tasks 增加 `resolution` 关闭结论字段。
///
/// 背景：状态（事到哪一步）与关闭结论（怎么收的场）是两个正交维度。
/// bug 进「已完成」不等于「已修复」——可能是暂缓/不予修复/重复/无法复现。
/// 若用看板列或标签表达「暂缓」，会把「暂缓」错误分类成「完成」的一种，
/// 污染修复率与燃尽口径（Jira Resolution / GitHub close-as-not-planned 同款范式）。
///
/// 不变式（service 层强制，非 DB 约束）：
/// 1. resolution 非空 ⇒ task_type='bug' 且位于完成列；
/// 2. bug 进完成列：请求值 ?? 原值 ?? 'fixed'；
/// 3. 出完成列自动置 NULL；
/// 4. 完成列内可改（修正误判）；
/// 5. 手动清 NULL 拒绝（清空由规则 3 覆盖）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE tasks ADD COLUMN IF NOT EXISTS resolution TEXT").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE tasks DROP COLUMN IF EXISTS resolution").await?;
        Ok(())
    }
}
