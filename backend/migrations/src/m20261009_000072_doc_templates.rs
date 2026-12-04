use sea_orm_migration::prelude::*;

/// 全局文档模板（用户 2026-10-09 拍板：「文档模板我想应该是全局共享」）。
///
/// ⚠️ **故意不带 `project_id` / `department_id`** —— 「全局共享」不是一种权限配置，
///    而是这张表里根本没有「属于谁」这个维度。带上任一列，语义就退化成「某项目/某部门的模板」，
///    权限模型立刻要跟着长出来。
///
/// 谁能用：任何登录用户（`GET /doc-templates` 只要求登录）。
/// 谁能改：内置的只有超管；非内置的创建者本人或超管（判据在
///        `modules/doc_templates/service.rs::require_writable`）。
///
/// `is_builtin = true` 的 5 条由本迁移直接插入（`created_by` 为 NULL ⇒ 无「创建者」）。
/// 内置模板**跟着版本走**：将来改内容就再加一条迁移 `UPDATE`（不要改这里，历史迁移不可变）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            r#"
            CREATE TABLE doc_templates (
                id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
                title        TEXT NOT NULL,
                description  TEXT,
                source       TEXT NOT NULL DEFAULT '',
                is_builtin   BOOLEAN NOT NULL DEFAULT false,
                created_by   UUID REFERENCES users(id) ON DELETE SET NULL,
                created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
                updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
            )
            "#,
        )
        .await?;

        // 列表按「内置在前、再按标题」排；标题唯一，避免出现两个同名模板
        db.execute_unprepared("CREATE UNIQUE INDEX idx_doc_templates_title ON doc_templates(title)").await?;
        db.execute_unprepared("CREATE INDEX idx_doc_templates_builtin ON doc_templates(is_builtin)").await?;

        // ---------- 内置模板（5 条） ----------
        // ⚠️ id 写死，方便将来用 UPDATE 升级内容
        db.execute_unprepared(
            r#"
            INSERT INTO doc_templates (id, title, description, source, is_builtin, created_by) VALUES
            ('11111111-1111-4111-8111-111111111101', '会议纪要', '会前定议程、会中记结论、会后落行动项', $md1$# 会议纪要

## 基本信息

- 会议主题：
- 时间 / 地点：
- 参会人：
- 记录人：

## 议程

1.
2.

## 讨论要点

-

## 结论

-

## 行动项

| 事项 | 负责人 | 截止时间 | 关联任务 |
| --- | --- | --- | --- |
|  |  |  |  |
$md1$, true, NULL),
            ('11111111-1111-4111-8111-111111111102', '周报', '本周做了什么、下周做什么、卡在哪', $md2$# 周报（YYYY-MM-DD ~ YYYY-MM-DD）

## 本周完成

-

## 进行中

-

## 下周计划

-

## 风险与需要支持

-

## 数据

| 指标 | 本周 | 上周 | 变化 |
| --- | --- | --- | --- |
|  |  |  |  |
$md2$, true, NULL),
            ('11111111-1111-4111-8111-111111111103', '项目复盘', '目标达成了吗、为什么、下次怎么改', $md3$# 项目复盘：<项目名>

## 一、当初的目标

-

## 二、实际结果

-

## 三、做得好的

-

## 四、做得不好的

-

## 五、下次要改的三件事

1.
2.
3.
$md3$, true, NULL),
            ('11111111-1111-4111-8111-111111111104', 'SOP（标准作业流程）', '把一件事拆成可照做的步骤', $md4$# SOP：<流程名>

**适用场景**：

**前置条件**：

## 步骤

| 序号 | 做什么 | 谁来做 | 产出物 | 注意事项 |
| --- | --- | --- | --- | --- |
| 1 |  |  |  |  |

## 常见问题

-

## 相关文档

-
$md4$, true, NULL),
            ('11111111-1111-4111-8111-111111111105', 'PRD（需求文档）', '背景、目标、范围、验收标准', $md5$# PRD：<需求名>

## 一、背景与问题

-

## 二、目标（可衡量）

-

## 三、范围

**做**：

**不做**：

## 四、方案

-

## 五、验收标准

-

## 六、影响面

- 涉及模块：
- 是否影响已有数据：
$md5$, true, NULL)
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE IF EXISTS doc_templates").await?;
        Ok(())
    }
}
