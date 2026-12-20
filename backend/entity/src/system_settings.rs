use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 系统级单例设置表：永远只存一行, id 固定为 'singleton'。
/// 目前有 kill_switch（紧急切断保险丝）与 SMTP 配置（docs/19 邮件通知）。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "system_settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub kill_switch_active: bool,
    pub kill_switch_reason: Option<String>,
    pub kill_switch_by: Option<Uuid>,
    pub kill_switch_at: Option<DateTime<Utc>>,
    /// 邮件投递开关（docs/19）：false 时 email worker 跳过投递，不入队不报错。
    pub smtp_enabled: bool,
    /// SMTP 配置 JSON { host, port, username, password, from, from_name, tls }；密码只写不回读。
    pub smtp_config: Option<serde_json::Value>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
