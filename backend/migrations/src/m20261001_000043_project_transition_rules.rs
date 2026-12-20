use sea_orm_migration::prelude::*;

/// 项目级可配置的状态流转规则表。
/// 每条规则按 (project_id, from_category, to_category, project_role, task_relation) 五维度匹配,
/// 全部维度可 NULL(NULL=通配); 命中后按 priority DESC 取最高优先级那条,
/// action ∈ { allow, block, require_approval } 决定流转结果。
/// 默认规则集在 up 里对每个已有项目做了回填, 等价于旧的 ensure_transition_allowed 逻辑。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            r#"
            CREATE TABLE project_transition_rules (
                id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
                project_id      UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,

                -- 匹配维度 (全部可 NULL, NULL=通配)
                from_category   TEXT,
                to_category     TEXT,
                project_role    TEXT,
                task_relation   TEXT,

                -- 决策
                action          TEXT NOT NULL DEFAULT 'allow',
                priority        INT NOT NULL DEFAULT 0,

                created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),

                UNIQUE(project_id, from_category, to_category, project_role, task_relation)
            )
            "#,
        )
        .await?;

        db.execute_unprepared("CREATE INDEX ptr_project_idx ON project_transition_rules(project_id)").await?;

        // 回填默认规则集 (翻译 ensure_transition_allowed 逻辑)
        // 优先级从高到低:
        //   100: manager -> allow (一切)
        //    90: reviewer -> allow (一切)
        //    85: assignee + to_category='done' -> block
        //    80: assignee -> allow (非 done, 上面 block 优先级更高所以 done 被挡)
        //     0: * -> block (兜底, 保证每条 transition 命中规则)
        db.execute_unprepared(
            r#"
            INSERT INTO project_transition_rules(project_id, from_category, to_category, project_role, task_relation, action, priority)
            SELECT p.id, NULL, NULL, 'manager', NULL, 'allow', 100 FROM projects p
            "#,
        )
        .await?;

        db.execute_unprepared(
            r#"
            INSERT INTO project_transition_rules(project_id, from_category, to_category, project_role, task_relation, action, priority)
            SELECT p.id, NULL, NULL, NULL, 'reviewer', 'allow', 90 FROM projects p
            "#,
        )
        .await?;

        db.execute_unprepared(
            r#"
            INSERT INTO project_transition_rules(project_id, from_category, to_category, project_role, task_relation, action, priority)
            SELECT p.id, NULL, 'done', NULL, 'assignee', 'block', 85 FROM projects p
            "#,
        )
        .await?;

        db.execute_unprepared(
            r#"
            INSERT INTO project_transition_rules(project_id, from_category, to_category, project_role, task_relation, action, priority)
            SELECT p.id, NULL, NULL, NULL, 'assignee', 'allow', 80 FROM projects p
            "#,
        )
        .await?;

        db.execute_unprepared(
            r#"
            INSERT INTO project_transition_rules(project_id, from_category, to_category, project_role, task_relation, action, priority)
            SELECT p.id, NULL, NULL, NULL, NULL, 'block', 0 FROM projects p
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP TABLE IF EXISTS project_transition_rules").await?;
        Ok(())
    }
}
