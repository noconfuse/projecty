use sea_orm_migration::prelude::*;

/// 规则忽略白名单（「忽略该规则」功能）。
///
/// `project_id` 语义：
/// - `NULL` = 全局忽略（该规则在所有项目都不再产生异常/告警，仅超管可建）；
/// - 某项目 id = 仅该项目忽略该规则（项目经理对自管项目可建）。
///
/// 唯一性两条路分开保证（Postgres 的 UNIQUE 对 NULL 不生效，NULL 行互不冲突）：
/// - 全局：`(rule) WHERE project_id IS NULL` 部分唯一索引，一条规则最多一条全局忽略；
/// - 项目级：`(rule, project_id) WHERE project_id IS NOT NULL`。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"CREATE TABLE alert_rule_ignores (
                     id         uuid PRIMARY KEY,
                     rule       varchar(16) NOT NULL,
                     project_id uuid,
                     reason     text,
                     created_by uuid        NOT NULL,
                     created_at timestamptz NOT NULL
                   )"#,
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("CREATE UNIQUE INDEX uq_alert_rule_ignores_global ON alert_rule_ignores (rule) WHERE project_id IS NULL")
            .await?;
        manager
            .get_connection()
            .execute_unprepared("CREATE UNIQUE INDEX uq_alert_rule_ignores_project ON alert_rule_ignores (rule, project_id) WHERE project_id IS NOT NULL")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE IF EXISTS alert_rule_ignores").await?;
        Ok(())
    }
}
