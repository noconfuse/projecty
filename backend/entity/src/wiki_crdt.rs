use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "wiki_crdt")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub wiki_id: Uuid,
    pub crdt_state: Vec<u8>,
    pub state_vector: Vec<u8>,
    pub update_count: i64,
    /// 当前正文的**逐行作者**（RLE，格式见 `modules/wiki/blame.rs`）。
    /// 与 `crdt_state` 同一时刻写入 ⇒ 两者始终对得上；为 null 表示还没记录过
    /// （存量数据 / 该文档从没被协作编辑过），读取侧按「全部未标注」处理。
    pub line_authors: Option<serde_json::Value>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
