use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "users")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(unique)]
    pub account: String,
    pub password_hash: String,
    pub display_name: String,
    pub email: Option<String>,
    pub system_role: String,
    pub user_type: String,
    pub is_active: bool,
    pub must_change_password: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    /// 新手引导完成时间;为空表示尚未完成/跳过引导。
    pub onboarded_at: Option<DateTime<Utc>>,
    /// 引导进度状态（JSON）:各引导组件的完成/跳过/折叠等细粒度标记,由 /me/onboarding 维护。
    pub onboarding_state: serde_json::Value,
    /// 是否接收邮件通知（docs/19）：范围与站内通知完全一致，单一布尔开关，默认关闭。
    pub email_notify_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<Uuid>,
    pub delete_reason: Option<String>,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
