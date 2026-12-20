use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Agent 一轮执行的完整链路（docs/07 P2）。
///
/// `trace` 是完整 JSON（steps 有序），列表查询只取摘要列、不拉它。
/// `risk` / `flags` 是网站端 E 系列规则跑出来的结果（不是助手侧传来的）。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "agent_run_traces")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub user_id: Uuid,
    /// 上报凭证的 Key id（鉴权上下文带入）。历史行可能为 None。
    pub api_key_id: Option<Uuid>,
    pub run_id: String,
    pub actor: String,
    pub connection: String,
    pub trigger: String,
    pub client: String,
    /// `completed` / `blocked` / `failed`
    pub verdict: String,
    /// `info` / `warn` / `high` / `critical`（E 系列最高命中等级）
    pub risk: String,
    /// E 系列命中规则（逗号分隔）
    pub flags: String,
    pub step_count: i32,
    #[sea_orm(column_type = "Json")]
    pub trace: Option<Json>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(belongs_to = "super::users::Entity", from = "Column::UserId", to = "super::users::Column::Id")]
    User,
}

impl Related<super::users::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::User.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
