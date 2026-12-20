use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "api_keys")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub key_hash: String,
    /// 可逆加密的明文（AES-256-GCM，密钥由 `JWT_SECRET` 派生）—— 仅用于本人回显。
    /// `None` = 升级前创建的旧 Key，无明文可回显。
    pub key_enc: Option<String>,
    /// L2：开启后，持本 Key 的 Agent 改任务高危字段（负责人/截止/预估工时）
    /// 不落库，先入 pending_changes 待人审（无人值守场景的 human-in-the-loop）。
    pub require_approval_for_high_risk: bool,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoked_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
