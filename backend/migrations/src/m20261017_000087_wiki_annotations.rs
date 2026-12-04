//! wiki_annotations 行内批注表。
//!
//! 批注锚点 = ProseMirror 文档 position (from_pos, to_pos) + 选中文本冗余
//! (anchor_text):编辑器内容被改后 position 会漂移,渲染时先按 position 取文本比对,
//! 不匹配再按 anchor_text 在文档里搜索回退。锚点不做复杂的 CRDT 漂移跟踪(MVP)。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(WikiAnnotations::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(WikiAnnotations::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(WikiAnnotations::WikiId).uuid().not_null())
                    .col(ColumnDef::new(WikiAnnotations::FromPos).integer().not_null())
                    .col(ColumnDef::new(WikiAnnotations::ToPos).integer().not_null())
                    .col(ColumnDef::new(WikiAnnotations::AnchorText).text().not_null().default(""))
                    .col(ColumnDef::new(WikiAnnotations::Body).text().not_null().default(""))
                    .col(ColumnDef::new(WikiAnnotations::AuthorId).uuid().not_null())
                    .col(ColumnDef::new(WikiAnnotations::CreatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(WikiAnnotations::UpdatedAt).timestamp_with_time_zone().not_null())
                    .col(ColumnDef::new(WikiAnnotations::ResolvedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(WikiAnnotations::DeletedAt).timestamp_with_time_zone())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_wiki_annotations_wiki")
                            .from(WikiAnnotations::Table, WikiAnnotations::WikiId)
                            .to(Wikis::Table, Wikis::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_wiki_annotations_author")
                            .from(WikiAnnotations::Table, WikiAnnotations::AuthorId)
                            .to(Users::Table, Users::Id),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(Index::create().name("idx_wiki_annotations_wiki").table(WikiAnnotations::Table).col(WikiAnnotations::WikiId).to_owned())
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(WikiAnnotations::Table).to_owned()).await
    }
}

#[derive(Iden)]
enum WikiAnnotations {
    Table,
    Id,
    WikiId,
    FromPos,
    ToPos,
    AnchorText,
    Body,
    AuthorId,
    CreatedAt,
    UpdatedAt,
    ResolvedAt,
    DeletedAt,
}

#[derive(Iden)]
enum Wikis {
    Table,
    Id,
}

#[derive(Iden)]
enum Users {
    Table,
    Id,
}
