use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 任务交接单（见迁移 `m20261011_000074_task_handovers`）。
///
/// 一轮一张新单：每张单是一篇项目文档（`wiki_id`），正文里固定两个小节。
/// `outcome` 为空 = 本轮还没评审过；出「评审中」时写 `approved` / `rejected`。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "task_handovers")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub task_id: Uuid,
    /// 第几轮，从 1 递增；(task_id, round_no) 唯一
    pub round_no: i32,
    pub wiki_id: Uuid,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    /// NULL = 还没评审；approved = 去完成列；rejected = 退回
    pub outcome: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
