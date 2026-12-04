use sea_orm_migration::prelude::*;

/// 给 project_transition_rules 的 TEXT 列补 CHECK 约束,
/// 把原来靠应用层保证的枚举值下沉到 DB 层。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        // action 必须是 allow / block / require_approval
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_action_check
                CHECK (action IN ('allow', 'block', 'require_approval'))
            "#,
        )
        .await?;

        // project_role 可 NULL, 非 NULL 时限定 manager / member / viewer
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_project_role_check
                CHECK (project_role IS NULL OR project_role IN ('manager', 'member', 'viewer'))
            "#,
        )
        .await?;

        // task_relation 可 NULL, 非 NULL 时限定 assignee / reviewer / reporter
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_task_relation_check
                CHECK (task_relation IS NULL OR task_relation IN ('assignee', 'reviewer', 'reporter'))
            "#,
        )
        .await?;

        // from_category 可 NULL, 非 NULL 时限定 todo / active / review / done
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_from_category_check
                CHECK (from_category IS NULL OR from_category IN ('todo', 'active', 'review', 'done'))
            "#,
        )
        .await?;

        // to_category 可 NULL, 非 NULL 时限定 todo / active / review / done
        db.execute_unprepared(
            r#"
            ALTER TABLE project_transition_rules
                ADD CONSTRAINT ptr_to_category_check
                CHECK (to_category IS NULL OR to_category IN ('todo', 'active', 'review', 'done'))
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT IF EXISTS ptr_to_category_check").await?;
        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT IF EXISTS ptr_from_category_check").await?;
        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT IF EXISTS ptr_task_relation_check").await?;
        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT IF EXISTS ptr_project_role_check").await?;
        db.execute_unprepared("ALTER TABLE project_transition_rules DROP CONSTRAINT IF EXISTS ptr_action_check").await?;

        Ok(())
    }
}
