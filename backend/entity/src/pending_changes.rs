use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// L2 高危变更审批单：API Key 开启「高风险变更需审批」后，Agent 的
/// 高危字段 update（负责人/评审人/截止/预估工时）不落库，先在此挂单；
/// 审批人 web 端批准后以原请求人身份重放 `payload` 生效。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "pending_changes")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 变更种类，目前只有 "task_update"（为将来其他高危操作预留）。
    pub change_type: String,
    pub task_id: Uuid,
    pub project_id: Uuid,
    /// 请求人 = API Key 属主（Agent 以其身份调用）。
    pub requester_user_id: Uuid,
    pub api_key_id: Option<Uuid>,
    /// "mcp" / "openapi"（重放时还原审计来源）。
    pub request_source: String,
    /// 原始 UpdateTaskRequest JSON（批准后原样重放）。
    pub payload: Json,
    /// 可读变更明细（Vec<DiffDisplayItem> 的 JSON，与 L1 回执同规则）。
    pub readable_items: Json,
    /// 本次触及的高危字段 key 列表（Vec<String>）。
    pub risk_fields: Json,
    /// 本次 diff 的全部字段 key（Vec<String>）—— 批准时逐字段判冲突，新单也按它取代旧单。
    pub fields: Json,
    /// 上述字段在挂单时的值（JSON 对象）：批准时“当前值 ≠ 基线”才算冲突。
    pub base_values: Json,
    /// 挂单时任务的 updated_at：**迁移前的老单**（fields 为空）仍用它做整行乐观锁；
    /// 新单走字段级比对，不带这个锁。
    pub task_updated_at: DateTime<Utc>,
    /// pending / approved / rejected / expired / superseded / cancelled
    /// （cancelled = 所属项目或任务被删除，单子作废）
    pub status: String,
    pub resolver_user_id: Option<Uuid>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolution_note: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
