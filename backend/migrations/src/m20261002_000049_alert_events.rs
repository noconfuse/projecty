use sea_orm_migration::prelude::*;

/// 新建 alert_events 告警去重表（docs/16 §4.2，三期-b）。
/// dedup_key 为主键：A 系列 `{rule}:{task_id|target_id|api_key_id}:{window_end 至秒}`，
/// H 系列 `{rule}:{log_id}`。PRIMARY KEY 冲突即已报过，scanner 崩溃重跑不重复通知。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"CREATE TABLE alert_events (
                     dedup_key   varchar(200) PRIMARY KEY,
                     rule        varchar(8)   NOT NULL,
                     level       varchar(8)   NOT NULL,
                     project_id  uuid,
                     task_id     uuid,
                     target_id   uuid,
                     log_id      uuid,
                     notified_at timestamptz  NOT NULL
                   )"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE alert_events").await?;
        Ok(())
    }
}
