use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 目录级授权(见迁移 `m20261008_000066_wiki_folder_grants`)。
///
/// 与 `wiki_grants` **逐列同构**,区别只有一个:外键指向 `wiki_folders.id` 而不是 `wikis.id`。
/// 判定的语义差别在 `service::check_kb_permission` 里 ——
/// **文档自己的授权优先,目录授权兜底**。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "wiki_folder_grants")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub folder_id: Uuid,
    /// `user` | `department`
    pub grantee_type: String,
    pub grantee_id: Uuid,
    /// `read` | `write`
    pub perm: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
