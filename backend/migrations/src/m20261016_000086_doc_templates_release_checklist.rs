//! 内置文档模板：新增「发布 Checklist」（流程类），并把 101-105 五条内置模板正文的首行 H1 去掉。
//!
//! 背景（用户 2026-10-16 拍板）：
//! - 发布 Checklist 的生命周期单位是「一次发布」，不是「一个项目」——放在项目模板包的
//!   initial_docs 里，第一个迭代勾完就废。它的正确归宿是全局文档模板：每次发布前
//!   从模板实例化一份带迭代名的 checklist，勾完即归档，下个迭代再建新的。
//! - 101-105 的正文都以 `# 标题` 开头，而 wiki 页面自身已渲染标题，实例化后会出现
//!   双标题（与项目模板包 initial_docs 修的是同一个问题）。106「交接单」正文以
//!   引用块开头，不受影响。
//!
//! 历史迁移不可变：不改 m20261009_000072 / m20261011_000074，用 UPDATE 刷存量。

use sea_orm_migration::prelude::*;

const CHECKLIST_ID: &str = "11111111-1111-4111-8111-111111111107";

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        // 第 7 个内置模板：发布 Checklist（流程类）
        db.execute_unprepared(&format!(
            r#"
            INSERT INTO doc_templates (id, title, description, source, is_builtin, created_by, category) VALUES
            ('{CHECKLIST_ID}', '发布 Checklist', '每次发布前逐项核对，勾完即归档；下个迭代再建新的', $md$- [ ] 代码已合并主干，CI 通过

- [ ] 链尾「测试」任务已完成，测试结论已输出

- [ ] 变更说明已写好（发布了什么、影响什么）

- [ ] 回滚方案已确认

- [ ] 发布窗口已通知相关方
$md$, true, NULL, '流程')
            ON CONFLICT (id) DO NOTHING
            "#
        ))
        .await?;

        // 101-105 去首行 H1（`# 标题` 及其后的空行）；regexp_replace 不带 g 只替换首个匹配
        db.execute_unprepared(
            r#"
            UPDATE doc_templates
            SET source = regexp_replace(source, '^#[^\n]*\n+', '')
            WHERE id IN (
                '11111111-1111-4111-8111-111111111101',
                '11111111-1111-4111-8111-111111111102',
                '11111111-1111-4111-8111-111111111103',
                '11111111-1111-4111-8111-111111111104',
                '11111111-1111-4111-8111-111111111105'
            )
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(&format!("DELETE FROM doc_templates WHERE id = '{CHECKLIST_ID}'")).await?;

        // 逐条把首行 H1 加回去（与 m20261009_000072 的原文一致）
        let restores = [
            ("11111111-1111-4111-8111-111111111101", "# 会议纪要"),
            ("11111111-1111-4111-8111-111111111102", "# 周报（YYYY-MM-DD ~ YYYY-MM-DD）"),
            ("11111111-1111-4111-8111-111111111103", "# 项目复盘：<项目名>"),
            ("11111111-1111-4111-8111-111111111104", "# SOP：<流程名>"),
            ("11111111-1111-4111-8111-111111111105", "# PRD：<需求名>"),
        ];
        for (id, h1) in restores {
            db.execute_unprepared(&format!("UPDATE doc_templates SET source = '{h1}' || E'\\n\\n' || source WHERE id = '{id}'"))
                .await?;
        }
        Ok(())
    }
}
