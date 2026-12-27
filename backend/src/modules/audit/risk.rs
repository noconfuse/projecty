//! 静态高风险规则（docs/14 §2，H1-H25）：按 `module × action × 少量上下文` 直接定级，无时序分析。
//!
//! 在 `enrich_logs` 管道内对每条日志求值；上下文（status category / 状态顺序 / 成员角色 / 工时记录）
//! 由调用方批量预取，单行求值零额外 DB 查询。
//!
//! 已知空规则（数据模型当前支撑不了，规则保留，入口/字段出现即生效）：
//! - H2  批量删除任务：当前无批量删除入口
//! - H16 「有子页面」升级：wikis 表无父子层级，删除一律 medium
//! - H17 覆盖式重写 >50%：save 日志无内容长度数据
//!
//! 有意为之的适配：
//! - H15 revert 复用 task×status_transition，日志上没有独立动作；
//!   改为标记「被纠偏的原日志」（review_status=corrected），语义等价——出过问题的操作本身。
//! - H7 跨级判定用 `project_statuses.sort_order`（项目自己排的顺序）而非写死的类别表，
//!   且**刻意不参考** `project_transition_rules` —— 规则表是事前控制，本规则是事后观察，
//!   控制失效（未配 / 配错 / 被删）时这一层必须独立成立。

use std::collections::{HashMap, HashSet};

use projecty_entity::operation_logs;
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}


#[derive(Clone, Debug, Serialize)]
pub struct RiskFlag {
    /// 规则编号，对应 docs/14 §2 的 H1-H25
    pub rule: &'static str,
    pub level: RiskLevel,
    pub reason: String,
}

/// 求值上下文：enrich_logs 批量预取。
pub struct RiskContext<'a> {
    /// status_id -> category（todo / active / review / done / canceled）
    pub status_categories: &'a HashMap<Uuid, String>,
    /// status_id -> 项目内状态顺序（`project_statuses.sort_order`），H7 跨级判定用
    pub status_orders: &'a HashMap<Uuid, i32>,
    /// (project_id, user_id) -> role（manager / member / viewer），H6 升级判断用
    pub member_roles: &'a HashMap<(Uuid, Uuid), String>,
    /// 有未删除工时记录的任务集合，H3 升级判断用
    pub tasks_with_worklogs: &'a HashSet<Uuid>,
}


// H1–H25 规则判定企业版真身在公开仓外，通过下面的接缝在构建期编入。
#[cfg(feature = "enterprise")]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../private-enterprise/include/audit/risk.rs"));


/// 社区版：H 系列规则判定不编进二进制，恒无风险标记（API 契约不变）。
#[cfg(not(feature = "enterprise"))]
pub fn evaluate(_log: &operation_logs::Model, _ctx: &RiskContext) -> Vec<RiskFlag> {
    Vec::new()
}

