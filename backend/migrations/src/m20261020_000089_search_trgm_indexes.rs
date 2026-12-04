use sea_orm_migration::prelude::*;

/// 全局搜索提速:pg_trgm 扩展 + `lower(col)` 表达式 GIN 索引(tasks / projects / wikis)。
///
/// 背景:全局搜索(search + wiki 两路)用 `LOWER(col) LIKE '%kw%'` 做大小写不敏感子串匹配。
/// 前导通配符使 B-tree 索引失效,数据量大后是全表扫描 + 逐行 lower(),wikis.search_vector
/// 是大文本列,成本最高。pg_trgm 的 GIN 索引支持任意位置的 LIKE 子串匹配(与通配符位置无关);
/// 查询写的是 `LOWER(col)`,所以索引建在 `lower(col)` 表达式上,查询代码零改动。
///
/// 边界:中文 ≥2~3 字符的查询词效果最佳;单字提取不出 trigram,退化为全扫(不比以前慢)。
/// NULL 行(description / search_vector 可空)不进索引 —— 它们本来就不命中 LIKE。
/// 代价:GIN 索引约为列数据的 20~50%(wikis.search_vector 是大头),写入多一次索引维护。
///
/// departments / users 不建:行数百级,全扫本来就只要几毫秒。
#[derive(DeriveMigrationName)]
pub struct Migration;

const INDEXES: &[&str] = &[
    "idx_tasks_title_trgm",
    "idx_tasks_description_trgm",
    "idx_tasks_task_key_trgm",
    "idx_projects_name_trgm",
    "idx_projects_description_trgm",
    "idx_projects_project_key_trgm",
    "idx_wikis_title_trgm",
    "idx_wikis_search_vector_trgm",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("CREATE EXTENSION IF NOT EXISTS pg_trgm").await?;
        // IF NOT EXISTS:库里手动建过同名索引时重跑不至于失败
        for stmt in [
            "CREATE INDEX IF NOT EXISTS idx_tasks_title_trgm ON tasks USING gin (lower(title) gin_trgm_ops)",
            "CREATE INDEX IF NOT EXISTS idx_tasks_description_trgm ON tasks USING gin (lower(description) gin_trgm_ops)",
            "CREATE INDEX IF NOT EXISTS idx_tasks_task_key_trgm ON tasks USING gin (lower(task_key) gin_trgm_ops)",
            "CREATE INDEX IF NOT EXISTS idx_projects_name_trgm ON projects USING gin (lower(name) gin_trgm_ops)",
            "CREATE INDEX IF NOT EXISTS idx_projects_description_trgm ON projects USING gin (lower(description) gin_trgm_ops)",
            "CREATE INDEX IF NOT EXISTS idx_projects_project_key_trgm ON projects USING gin (lower(project_key) gin_trgm_ops)",
            "CREATE INDEX IF NOT EXISTS idx_wikis_title_trgm ON wikis USING gin (lower(title) gin_trgm_ops)",
            "CREATE INDEX IF NOT EXISTS idx_wikis_search_vector_trgm ON wikis USING gin (lower(search_vector) gin_trgm_ops)",
        ] {
            db.execute_unprepared(stmt).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        // 只 DROP 索引,不 DROP EXTENSION:别的库对象可能也在用 pg_trgm
        for name in INDEXES {
            db.execute_unprepared(&format!("DROP INDEX IF EXISTS {name}")).await?;
        }
        Ok(())
    }
}
