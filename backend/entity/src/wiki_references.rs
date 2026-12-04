use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 文档引用（见迁移 `m20261009_000071_wiki_references` 的文件头：为什么必须落表）。
///
/// 由 `modules/wiki/service.rs::refresh_references` 在**每次保存**时整篇重建。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "wiki_references")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 引用的**来源**文档
    pub source_wiki_id: Uuid,
    /// `wiki` | `task`
    pub kind: String,
    /// `kind='wiki'` 时的目标文档 id
    pub target_id: Option<Uuid>,
    /// `kind='task'` 时的任务 key（如 `ALT6-12`）
    pub target_key: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
