//! doc_templates 增加 category 分类列。
//!
//! 分类是产品资产维度（内置模板按用途归类），用户自建模板归「通用」。
//! 不改历史迁移，新列默认值即覆盖存量用户模板。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(DocTemplates::Table)
                    .add_column_if_not_exists(ColumnDef::new(DocTemplates::Category).string_len(32).not_null().default("通用"))
                    .to_owned(),
            )
            .await?;

        // 内置模板按用途归类
        let updates = [
            ("11111111-1111-4111-8111-111111111101", "会议"),
            ("11111111-1111-4111-8111-111111111102", "汇报"),
            ("11111111-1111-4111-8111-111111111103", "复盘"),
            ("11111111-1111-4111-8111-111111111104", "流程"),
            ("11111111-1111-4111-8111-111111111105", "需求"),
            ("11111111-1111-4111-8111-111111111106", "交接"),
        ];
        let db = manager.get_connection();
        for (id, category) in updates {
            db.execute_unprepared(&format!("UPDATE doc_templates SET category = '{category}' WHERE id = '{id}'")).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.alter_table(Table::alter().table(DocTemplates::Table).drop_column(DocTemplates::Category).to_owned()).await
    }
}

#[derive(Iden)]
enum DocTemplates {
    Table,
    Category,
}
