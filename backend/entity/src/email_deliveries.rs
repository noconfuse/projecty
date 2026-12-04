use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "email_deliveries")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 收件人（站内用户）
    pub user_id: Uuid,
    /// 溯源：指向 notifications 行
    pub notification_id: Option<Uuid>,
    pub event_type: String,
    pub project_key: Option<String>,
    pub task_key: Option<String>,
    /// 文档变更邮件的深链目标（docs/15 §7）。任务类投递为 NULL。
    pub wiki_id: Option<Uuid>,
    /// 快照，后续改名不影响邮件正文
    pub summary: String,
    pub subject: String,
    /// 投递快照（用户后改邮箱不影响已入队）
    pub to_email: String,
    pub status: String,
    pub attempts: i32,
    pub next_retry_at: Option<DateTime<Utc>>,
    pub sent_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
