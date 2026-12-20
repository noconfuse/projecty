use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "project_transition_rules")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub project_id: Uuid,
    /// NULL = 通配 (不限 from category)
    pub from_category: Option<String>,
    /// NULL = 通配 (不限 to category)
    pub to_category: Option<String>,
    /// 'manager' | 'member' | 'viewer' 或 NULL = 通配
    pub project_role: Option<String>,
    /// 'assignee' | 'reviewer' | 'reporter' 或 NULL = 通配
    pub task_relation: Option<String>,
    /// 'allow' | 'block' | 'require_handover' | 'allow_incomplete_subtasks'
    /// （后两个是存在性开关，不参与优先级竞争：require_handover=进出评审中需交接单；
    /// allow_incomplete_subtasks=主任务进评审中豁免「子任务全完成」门槛；
    /// 历史占位 'require_approval' 已下线，存量按 block 处理）
    pub action: String,
    pub priority: i32,
    /// 仅 action='require_handover' 使用：交接单门槛适用的任务类型列表。
    /// NULL = 全部类型通配（历史行为）；非 NULL 时仅数组内类型触发门槛。
    pub task_types: Option<Vec<String>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
