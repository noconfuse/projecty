use sea_orm_migration::prelude::*;

/// operation_logs.module 取值归一：'projects' → 'project'。
///
/// 历史分裂：正常创建项目走 projects/service.rs write_project_log（module 硬编码 "project"），
/// 模板建项目走 project_templates/service.rs write_template_apply_log（误写成 "projects"）。
/// 两者 action 都是 create、target_type 都是 project，本应同 module —— 分裂导致 risk.rs
/// 按 ("project", ...) 匹配的规则盖不住模板路径，facets 的 module 筛选项也裂成两条。
/// 代码侧已统一为 "project"，本迁移把存量 'projects' 行刷回来。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("UPDATE operation_logs SET module = 'project' WHERE module = 'projects'")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 只对「模板建项目」那类行回滚（action=create 且 diff 带 template_id），
        // 避免把本来就是 'project' 的行误伤 —— 回滚范围与 up 严格同集。
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE operation_logs SET module = 'projects' \
                 WHERE module = 'project' AND action = 'create' AND diff->>'template_id' IS NOT NULL",
            )
            .await?;
        Ok(())
    }
}
