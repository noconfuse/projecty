use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "wikis")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    /// 文档所在目录(wiki_folders.id),未分类为 None。
    /// 列由迁移 m20260922_000039_wiki_folders 加上;此前 entity 漏了这个字段,
    /// 导致后端返回体里没有 folder_id、前端所有文档都落进「未分类」。
    pub folder_id: Option<Uuid>,
    /// 仅 scope='global' 有意义:private(默认) | public
    pub visibility: String,
    pub kind: String,
    pub title: String,
    pub slug: Option<String>,
    pub content_ast: Option<serde_json::Value>,
    pub search_vector: Option<String>,
    pub version: i32,
    /// 非空 = 内置文档（由二进制播种，如产品使用手册）。内置文档**任何人不可修改**，
    /// 且升级时按 `builtin_key` 找到它、整篇重建。见 `modules/wiki/manual.rs`。
    pub builtin_key: Option<String>,
    pub last_modified_by: Option<Uuid>,
    pub last_modified_at: DateTime<Utc>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
