use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Agent 出站审计事件（由员工机器上的朴捷助手上报，docs/07 P2）。
///
/// 风险标签由助手侧按 rule 直接映射（`info` / `warn` / `high`），
/// 不是估算出来的指数；网页端据此做审查与过滤。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "agent_egress_events")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 上报用的 API Key 属主（事件的真实身份，不信事件体里的 actor 字符串）。
    pub user_id: Uuid,
    /// 上报凭证的 Key id（鉴权上下文带入）。历史行可能为 None。
    pub api_key_id: Option<Uuid>,
    pub run_id: String,
    /// 连接名（人话），来自助手侧事件。
    pub actor: String,
    /// `builtin:web_fetch` / `builtin:command` / `acp:<client>` / `connect` / `http`。
    pub source: String,
    pub target: String,
    pub method: String,
    /// `allow` / `deny`。
    pub decision: String,
    /// `read` / `egress` / `inspect`。
    pub direction: String,
    /// `info` / `warn` / `high`。
    pub risk: String,
    /// `allow:read` / `deny:default` / `deny:sensitive-fingerprint` …
    pub rule: String,
    pub skill: Option<String>,
    /// 事件发生时刻（助手侧时间）。
    pub occurred_at: DateTime<Utc>,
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
