use sea_orm_migration::prelude::*;

/// 任务交接单（用户 2026-10-11 拍板：**一轮一张新单**）。
///
/// 一张交接单 = 一篇**项目文档**，正文里固定两个小节：「交付内容」（交付方填）、
/// 「评审结果」（评审方填）。门槛（见 `modules/handovers/service.rs`）：
/// - 进「评审中」：最新一轮交接单的「交付内容」必须已填，且该轮尚未评审过；
/// - 出「评审中」：最新一轮交接单的「评审结果」必须已填。
///
/// 为什么**一轮一行**而不是「任务上存一个字段」：整篇覆盖写文档有写残风险，
/// 且「上一轮的评审结果」不会自己消失 —— 每轮一张新单从结构上规避这两件事。
///
/// 出「评审中」时把结论写回 `outcome`：去完成列 = `approved`，其余 = `rejected`。
/// `outcome IS NULL` 表示本轮还没评审过（进「评审中」的判据之一）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            r#"
            CREATE TABLE task_handovers (
                id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
                task_id     UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                round_no    INTEGER NOT NULL,
                wiki_id     UUID NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
                created_by  UUID NOT NULL REFERENCES users(id),
                created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
                outcome     TEXT,
                reviewed_at TIMESTAMPTZ,
                UNIQUE (task_id, round_no),
                CONSTRAINT ck_task_handovers_round CHECK (round_no > 0),
                CONSTRAINT ck_task_handovers_outcome CHECK (outcome IS NULL OR outcome IN ('approved', 'rejected'))
            )
            "#,
        )
        .await?;

        // 任务详情页列出轮次（按 task 查、按 round_no 取最新）
        db.execute_unprepared("CREATE INDEX idx_task_handovers_task ON task_handovers(task_id)").await?;
        // 文档侧反查（文档被删时前端要能提示「这张单没了」）
        db.execute_unprepared("CREATE INDEX idx_task_handovers_wiki ON task_handovers(wiki_id)").await?;

        // ---------- 内置「交接单」模板 ----------
        // ⚠️ 两个小节下面**必须是空的**：判「填没填」靠的就是小节正文非空，
        //    模板里塞任何占位文字（哪怕一个 `-`）都会让门槛形同虚设。
        // ⚠️ id 写死，将来改内容用新的迁移 UPDATE（历史迁移不可变）。
        db.execute_unprepared(
            r#"
            INSERT INTO doc_templates (id, title, description, source, is_builtin, created_by) VALUES
            ('11111111-1111-4111-8111-111111111106', '交接单', '任务交付-评审用的单据：交付方填「交付内容」，评审方填「评审结果」；两半都填齐任务才能流转', $md$> 交付方填「交付内容」，评审方填「评审结果」；两半都填齐，任务才能流转。

## 交付内容

## 评审结果
$md$, true, NULL)
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP TABLE IF EXISTS task_handovers").await?;
        db.execute_unprepared("DELETE FROM doc_templates WHERE id = '11111111-1111-4111-8111-111111111106'").await?;
        Ok(())
    }
}
