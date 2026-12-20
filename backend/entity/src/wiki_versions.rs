use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "wiki_versions")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub wiki_id: Uuid,
    pub version_number: i64,
    pub kind: String,
    pub ast_snapshot: serde_json::Value,
    /// markdown 原文快照: ast_snapshot 是有损派生视图, 回滚/预览须用原文
    pub markdown_snapshot: String,
    pub commit_message: Option<String>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    /// 这一版正文的**逐行作者**（快照那一刻从 `wiki_crdt.line_authors` 抄过来）。
    /// 为 null = 未标注（该版早于本功能，或当时对齐校验没过）。
    /// ⚠️ 只在 `markdown_snapshot` 是原文时才有意义 —— 旧版正文是从 AST 重建的，
    /// 行数对不上，标注会整体错位，所以 `to_view` 只在有原文时才带出来。
    pub line_authors: Option<serde_json::Value>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
