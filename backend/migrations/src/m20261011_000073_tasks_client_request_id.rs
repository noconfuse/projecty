use sea_orm_migration::prelude::*;

/// 任务创建幂等键（docs/21 多 Agent 写并发治理，P0 第 1 步）。
///
/// `client_request_id` 由**发起方**（Agent / 前端 / import_tasks 调用方）生成并持有：
/// - 两个 Agent（或一个 Agent 重试）同意图建同一个任务时，只要传同一个
///   `client_request_id`，后到者就会被唯一索引拦住 → 返回 409 + 已建 task_key，
///   Agent 收割既有任务而非新建；
/// - 幂等键天然属于「每个 Agent 自己」：他每次尝试都能带上同一个 id，后端零猜测。
///
/// 唯一索引粒度：`project_id + client_request_id`（对根任务与子任务都成立，因为
/// 子任务也有 project_id）。只对未删除行生效（`WHERE deleted_at IS NULL`），
/// 删除后同一 client_request_id 可复用（删除=那次意图已终结）。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            r#"
            ALTER TABLE tasks
                ADD COLUMN client_request_id TEXT
            "#,
        )
        .await?;

        db.execute_unprepared(
            r#"
            CREATE UNIQUE INDEX tasks_client_request_id_key
                ON tasks (project_id, client_request_id)
                WHERE client_request_id IS NOT NULL AND deleted_at IS NULL
            "#,
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP INDEX IF EXISTS tasks_client_request_id_key").await?;
        db.execute_unprepared("ALTER TABLE tasks DROP COLUMN IF EXISTS client_request_id").await?;
        Ok(())
    }
}
