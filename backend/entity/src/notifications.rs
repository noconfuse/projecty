use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "notifications")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 接收人。
    pub user_id: Uuid,
    /// assigned / review_requested / commented / status_changed / mentioned / risk_alert。
    pub r#type: String,
    /// 触发人显示名,写入时快照。risk_alert 固定为「系统」。
    pub actor_name: String,
    /// 任务 Key 快照,用于前端深链。risk_alert 可无任务归属（三期-b 起 nullable）。
    pub task_key: Option<String>,
    pub project_key: Option<String>,
    /// 文档变更通知的深链目标（docs/15 §7）。任务类通知为 NULL。
    pub wiki_id: Option<Uuid>,
    /// 告警通知（risk_alert）的深链目标日志：H 系列告警由单条操作日志触发，
    /// 前端点击后落到审计列表并打开该日志详情。A 系列告警与其他通知为 NULL。
    pub log_id: Option<Uuid>,
    /// 风险告警等级快照（low/medium/high/critical）：通知列表直接展示等级徽标。
    /// 仅 risk_alert 有值，其余通知类型恒为 NULL。
    pub risk_level: Option<String>,
    /// 完整文案快照,任务后续改名不影响历史展示。
    pub summary: String,
    /// **这条通知为什么发给我**（projecty-agent/docs/23 §7.6）：`assignee` / `reviewer` / `reporter` / `other`。
    /// 告警类与文档类无任务角色 ⇒ NULL。运行器（`agentd`）靠它区分「轮到我了」与「只是通知我」。
    pub recipient_role: Option<String>,
    pub read_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
