use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "operation_logs")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub actor_user_id: Uuid,
    pub module: String,
    pub action: String,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub target_type: String,
    pub target_id: Option<Uuid>,
    pub summary: String,
    pub diff: Option<Json>,
    pub snapshot: Option<Json>,
    /// 调用入口: web(浏览器) / mcp(MCP Adapter) / openapi(通用 API Key) / system(系统自动)
    #[sea_orm(default_value = "web")]
    pub request_source: String,
    /// 通过 API Key 认证时记录 Key id, 可区分不同 Agent 来源
    pub api_key_id: Option<Uuid>,
    /// MCP / OpenAPI 调用入参快照 (审计 Agent 意图)
    pub input_snapshot: Option<Json>,
    /// MCP / OpenAPI 调用返回快照 (审计 Agent 幻觉)
    pub output_snapshot: Option<Json>,
    /// 外部 Agent 身份元数据: { name, version, model, ... }
    pub agent_info: Option<Json>,
    /// 执行结果: success(成功) / blocked(被流转规则拒绝)
    #[sea_orm(default_value = "success")]
    pub result: String,
    /// 人工纠偏状态: none / reviewed / corrected
    #[sea_orm(default_value = "none")]
    pub review_status: String,
    /// 人工纠偏备注
    pub review_note: Option<String>,
    /// 执行纠偏的审计员
    pub reviewed_by: Option<Uuid>,
    /// 纠偏时间
    pub reviewed_at: Option<DateTime<Utc>>,
    /// 产生这条日志的 HTTP 请求 id（与访问日志、响应头 `x-request-id` 同一个值）。
    /// 历史数据为 NULL：这一列上线前没有该信息，不回溯。
    pub request_id: Option<String>,
    /// agent 声明代码工作时带的 commit hash，作幂等键（部分唯一索引，仅非空）。
    /// 只有 `module=code` 的声明日志会有值，其余为 NULL。
    pub commit_hash: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
