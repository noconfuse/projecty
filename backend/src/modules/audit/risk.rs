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

#[cfg(feature = "enterprise")]
impl RiskLevel {
    fn bump(self) -> Self {
        match self {
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High | Self::Critical => Self::Critical,
        }
    }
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

#[cfg(feature = "enterprise")]
impl RiskContext<'_> {
    fn status_category(&self, id: Uuid) -> Option<&str> {
        self.status_categories.get(&id).map(String::as_str)
    }

    /// 状态在项目内的次序。取自 `project_statuses.sort_order` —— 该字段在所有写入路径上
    /// 都是连续的 0..n-1（建项目种子 / CSV 导入追加 / 模板 / 看板重排），
    /// 故「序号差 ≥ 2」等价于「中间至少跳过一个状态」。
    fn status_order(&self, id: Uuid) -> Option<i32> {
        self.status_orders.get(&id).copied()
    }

    /// 操作者是否为项目 manager（查不到角色视为非 manager，按设计字面升级）
    fn actor_is_manager(&self, project_id: Option<Uuid>, user_id: Uuid) -> bool {
        project_id.and_then(|pid| self.member_roles.get(&(pid, user_id))).is_some_and(|role| role == "manager")
    }
}

/// 对单条日志求值，返回命中的风险标记（未命中返回空——§5.6 的「默认 low 仅标记」
/// 由展示层兜底：无 flags 即普通操作，不产生噪音标记）。
///
/// H1–H25 规则判定属企业版：社区版构建不含任何规则匹配代码，恒返回空。
#[cfg(feature = "enterprise")]
pub fn evaluate(log: &operation_logs::Model, ctx: &RiskContext) -> Vec<RiskFlag> {
    // 三期-a：只对执行成功的日志求值——被规则拒绝 (result='blocked') 的操作未实际生效，
    // 不产生 H 系列风险标记（由 A8 在异常事件侧单独覆盖拒绝风暴）。
    if log.result != "success" {
        return Vec::new();
    }

    let mut flags: Vec<RiskFlag> = Vec::new();

    // H15 纠偏信号（独立于 module×action）：该日志对应的操作被人工回退过
    if log.review_status == "corrected" {
        flags.push(RiskFlag {
            rule: "H15",
            level: RiskLevel::Medium,
            reason: "该操作被人工纠偏，说明出过问题，需确认纠偏正确".to_owned(),
        });
    }

    match (log.module.as_str(), log.action.as_str()) {
        // ---- H1 删除/归档项目 ----
        ("project", "logical_delete") => flags.push(flag("H1", RiskLevel::Critical, "删除项目：整个项目数据与历史受影响")),
        ("project", "archive") => flags.push(flag("H1", RiskLevel::Critical, "归档项目：整个项目进入只读归档")),

        // ---- H11/H12/H20 项目成员与授权 ----
        ("project", "member_update") => {
            let to_role = json_str(&log.diff, "to_role");
            if to_role == Some("manager") {
                flags.push(flag("H11", RiskLevel::High, "成员角色提升为 manager：权限放大，manager 在规则引擎里 allow 一切"));
            }
        }
        ("project", "member_add") => {
            // 直接以 manager 身份加入，等同 H11 的权限放大
            let role = json_str(&log.diff, "role");
            if role == Some("manager") {
                flags.push(flag("H11", RiskLevel::High, "新成员直接授予 manager：权限放大"));
            }
        }
        ("project", "member_revoke") => flags.push(flag("H12", RiskLevel::Medium, "移除项目成员：其名下任务可能成孤儿")),
        ("project", "department_grant") | ("project", "department_revoke") => flags.push(flag("H20", RiskLevel::Medium, "部门级授权变更：权限影响面大于单成员")),

        // ---- H3 删除任务 ----
        ("task", "logical_delete") => {
            let done = log
                .snapshot
                .as_ref()
                .and_then(|s| s.get("status_id"))
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
                .and_then(|id| ctx.status_category(id))
                == Some("done");
            let has_worklogs = log.task_id.is_some_and(|tid| ctx.tasks_with_worklogs.contains(&tid));
            if done || has_worklogs {
                let why = if done { "已完成任务承载交付记录" } else { "任务有工时记录" };
                flags.push(flag("H3", RiskLevel::High, &format!("删除任务：{why}")));
            } else {
                flags.push(flag("H3", RiskLevel::Medium, "删除任务"));
            }
        }

        // ---- H6/H7 状态敏感流转（move 跨状态列同等对待） ----
        ("task", "status_transition") | ("task", "move") => {
            let from_id = json_uuid(&log.diff, "from_status_id");
            let to_id = json_uuid(&log.diff, "to_status_id");
            let from_cat = from_id.and_then(|id| ctx.status_category(id));
            let to_cat = to_id.and_then(|id| ctx.status_category(id));
            if let (Some(from), Some(to)) = (from_cat, to_cat) {
                if from == "done" && to != "done" {
                    // H6 回退已完成；操作者非 manager 再升一级（high → critical）
                    let mut level = RiskLevel::High;
                    let mut reason = "已完成任务被回退：影响交付承诺与统计口径".to_owned();
                    if !ctx.actor_is_manager(log.project_id, log.actor_user_id) {
                        level = level.bump();
                        reason.push_str("；操作者非 manager，升级");
                    }
                    flags.push(flag("H6", level, &reason));
                } else if from != "done" && from != "canceled" && to != "canceled" {
                    // H7 跨级跃迁：按项目自己的状态顺序（sort_order）算跨度，而不是写死的类别表。
                    // 刻意**不问** project_transition_rules —— 规则表是事前控制，本规则是事后观察；
                    // 控制失效（未配 / 配错 / 被删）时这一层必须仍然独立成立，否则审计失去意义。
                    // 终态不参与：从终态出发的流转另有语义（H6 管 done 回退），进入 canceled 是终止而非跳级。
                    let span = from_id.and_then(|id| ctx.status_order(id)).zip(to_id.and_then(|id| ctx.status_order(id))).map(|(f, t)| t - f);
                    if span.is_some_and(|d| d >= 2) {
                        flags.push(flag("H7", RiskLevel::Medium, "跨级跃迁：跳过中间状态，可能绕过评审/验收环节"));
                    }
                }
            }
        }

        // ---- H8/H9/H10 责任与承诺变更 ----
        ("task", "update") => {
            let Some(diff) = log.diff.as_ref() else { return flags };
            if diff.get("assignee_id").is_some() {
                flags.push(flag("H8", RiskLevel::Medium, "修改任务负责人：任务所有权转移，责任链变化"));
            }
            if diff.get("reviewer_id").is_some() {
                flags.push(flag("H9", RiskLevel::Low, "修改评审人：影响验收环节"));
            }
            if diff.get("due_at").is_some() || diff.get("estimated_hours").is_some() {
                // 任务进行中或已完成时更敏感：影响排期承诺与统计
                let active = log
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.get("status_id"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .and_then(|id| ctx.status_category(id))
                    .is_some_and(|c| c == "active" || c == "done");
                let (level, what) = if active { (RiskLevel::Medium, "进行中/已完成任务") } else { (RiskLevel::Low, "任务") };
                flags.push(flag("H10", level, &format!("修改{what}的截止时间/预估工时：影响排期承诺与统计")));
            }
        }

        // ---- H25 数据导出（外泄路径留痕） ----
        ("task", "export") => flags.push(flag("H25", RiskLevel::Low, "导出任务数据：外泄路径留痕")),
        ("wiki", "export") => flags.push(flag("H25", RiskLevel::Low, "导出文档：外泄路径留痕")),
        ("audit", "project_logs_export") | ("audit", "task_logs_export") | ("audit", "admin_logs_export") => flags.push(flag("H25", RiskLevel::Low, "导出操作日志：外泄路径留痕")),

        // ---- H16/H18/H24 wiki ----
        ("wiki", "delete") => flags.push(flag("H16", RiskLevel::Medium, "删除文档：知识资产丢失（有版本历史可恢复）")),
        ("wiki", "version_restore") => flags.push(flag("H18", RiskLevel::Medium, "版本回滚：纠偏信号，说明内容出过问题")),
        ("wiki", "grant_created") | ("wiki", "grant_updated") | ("wiki", "grant_revoked") => flags.push(flag("H24", RiskLevel::Low, "文档级授权变更")),

        // ---- H5 评论 ----
        ("comment", "comment_deleted") => flags.push(flag("H5", RiskLevel::Low, "删除评论：影响沟通追溯")),

        // ---- H13 身份凭证 ----
        ("auth", "api_key_created") => flags.push(flag("H13", RiskLevel::Medium, "签发 API Key：异常签发可能是盗号或私自发放")),
        ("auth", "api_key_revoked") => flags.push(flag("H13", RiskLevel::Medium, "吊销 API Key")),

        // ---- H14 治理规则变更（元操作） ----
        ("transition_rules", "rule_create") | ("transition_rules", "rule_update") | ("transition_rules", "rule_delete") | ("transition_rules", "rule_matrix_apply") => {
            flags.push(flag("H14", RiskLevel::High, "变更流转规则：一次误配影响后续所有流转，建议抽查后续操作"))
        }

        // ---- H19 webhook ----
        ("webhook", "webhook_created") | ("webhook", "webhook_deleted") => flags.push(flag("H19", RiskLevel::High, "webhook 变更：外推 URL 是数据外泄通道")),

        // ---- H21 用户治理 ----
        ("users", "create") => flags.push(flag("H21", RiskLevel::Medium, "创建用户：身份治理操作")),
        ("users", "update") => flags.push(flag("H21", RiskLevel::Medium, "修改用户：身份治理操作")),

        // ---- H22/H23 自定义字段 ----
        ("custom_fields", "field_deleted") => flags.push(flag("H22", RiskLevel::Medium, "删除自定义字段：级联删除全项目任务字段值")),
        ("custom_fields", "values_upserted") => flags.push(flag("H23", RiskLevel::Low, "更新任务业务字段值：篡改感知")),

        _ => {}
    }

    flags
}

/// 社区版：H 系列规则判定不编进二进制，恒无风险标记（API 契约不变）。
#[cfg(not(feature = "enterprise"))]
pub fn evaluate(_log: &operation_logs::Model, _ctx: &RiskContext) -> Vec<RiskFlag> {
    Vec::new()
}

#[cfg(feature = "enterprise")]
fn flag(rule: &'static str, level: RiskLevel, reason: &str) -> RiskFlag {
    RiskFlag {
        rule,
        level,
        reason: reason.to_owned(),
    }
}

#[cfg(feature = "enterprise")]
fn json_str<'a>(value: &'a Option<serde_json::Value>, key: &str) -> Option<&'a str> {
    value.as_ref()?.get(key)?.as_str()
}

#[cfg(feature = "enterprise")]
fn json_uuid(value: &Option<serde_json::Value>, key: &str) -> Option<Uuid> {
    Uuid::parse_str(json_str(value, key)?).ok()
}

#[cfg(all(test, feature = "enterprise"))]
mod tests {
    use super::*;
    use chrono::Utc;
    use serde_json::json;

    /// 一套「默认四状态 + 已取消」的项目状态，供 H6/H7 判定用例复用。
    struct Fixture {
        ids: HashMap<&'static str, Uuid>,
        categories: HashMap<Uuid, String>,
        orders: HashMap<Uuid, i32>,
        roles: HashMap<(Uuid, Uuid), String>,
        worklogs: HashSet<Uuid>,
    }

    fn fixture() -> Fixture {
        let mut ids = HashMap::new();
        let mut categories = HashMap::new();
        let mut orders = HashMap::new();
        for (key, category, order) in [("todo", "todo", 0), ("active", "active", 1), ("review", "review", 2), ("done", "done", 3), ("canceled", "canceled", 4)] {
            let id = Uuid::new_v4();
            ids.insert(key, id);
            categories.insert(id, category.to_owned());
            orders.insert(id, order);
        }
        Fixture {
            ids,
            categories,
            orders,
            roles: HashMap::new(),
            worklogs: HashSet::new(),
        }
    }

    fn base_log() -> operation_logs::Model {
        operation_logs::Model {
            id: Uuid::new_v4(),
            actor_user_id: Uuid::new_v4(),
            module: String::new(),
            action: String::new(),
            project_id: None,
            task_id: None,
            target_type: "task".to_owned(),
            target_id: None,
            summary: String::new(),
            diff: None,
            snapshot: None,
            request_source: "web".to_owned(),
            api_key_id: None,
            input_snapshot: None,
            output_snapshot: None,
            agent_info: None,
            result: "success".to_owned(),
            review_status: "none".to_owned(),
            review_note: None,
            reviewed_by: None,
            reviewed_at: None,
            request_id: None,
            commit_hash: None,
            created_at: Utc::now(),
        }
    }

    impl Fixture {
        fn ctx(&self) -> RiskContext<'_> {
            RiskContext {
                status_categories: &self.categories,
                status_orders: &self.orders,
                member_roles: &self.roles,
                tasks_with_worklogs: &self.worklogs,
            }
        }

        /// 造一条 task×status_transition 日志（from → to 都是本 fixture 里的状态）
        fn transition(&self, from: &str, to: &str) -> operation_logs::Model {
            let mut log = base_log();
            log.module = "task".to_owned();
            log.action = "status_transition".to_owned();
            log.diff = Some(json!({
                "from_status_id": self.ids[from].to_string(),
                "to_status_id": self.ids[to].to_string(),
            }));
            log
        }
    }

    fn hit_rules(log: &operation_logs::Model, ctx: &RiskContext) -> Vec<&'static str> {
        evaluate(log, ctx).into_iter().map(|f| f.rule).collect()
    }

    #[test]
    fn h7_fires_when_a_status_is_jumped_over() {
        // 回归（2026-10-04）：旧实现用写死的 `category_rank`（只认 in_progress，不认 active/review），
        // 又带一个 `to != "done"`，导致 docs/14 §2 自己举的例子「todo → done」永远命中不了。
        let f = fixture();
        let ctx = f.ctx();
        assert_eq!(hit_rules(&f.transition("todo", "done"), &ctx), vec!["H7"]);
        assert_eq!(hit_rules(&f.transition("active", "done"), &ctx), vec!["H7"]);
        assert_eq!(hit_rules(&f.transition("todo", "review"), &ctx), vec!["H7"]);
    }

    #[test]
    fn h7_ignores_adjacent_and_terminal_moves() {
        let f = fixture();
        let ctx = f.ctx();
        // 相邻一步不算跳级
        assert!(hit_rules(&f.transition("todo", "active"), &ctx).is_empty());
        assert!(hit_rules(&f.transition("review", "done"), &ctx).is_empty());
        // 取消是终止，不是跳级
        assert!(hit_rules(&f.transition("todo", "canceled"), &ctx).is_empty());
        // 从终态出发另有语义：done 回退归 H6，不重复记 H7
        assert_eq!(hit_rules(&f.transition("done", "todo"), &ctx), vec!["H6"]);
    }

    #[test]
    fn h7_follows_the_projects_own_status_order() {
        // H7 的基准是项目自己排的顺序（sort_order），不是写死的类别表：
        // 同样一对状态，项目把顺序改了，命中与否就要跟着变。
        let f = fixture();
        let ctx = f.ctx();
        // 默认顺序 待处理 0 / 进行中 1 / 评审中 2 / 已完成 3
        assert_eq!(hit_rules(&f.transition("todo", "review"), &ctx), vec!["H7"], "默认顺序下 待处理 → 评审中 跳过了「进行中」");

        // 把「评审中」拖到最前：评审中 0 / 待处理 1 / 进行中 2 / 已完成 3
        let mut orders = f.orders.clone();
        for (key, order) in [("review", 0), ("todo", 1), ("active", 2), ("done", 3), ("canceled", 4)] {
            orders.insert(f.ids[key], order);
        }
        let ctx = RiskContext {
            status_categories: &f.categories,
            status_orders: &orders,
            member_roles: &f.roles,
            tasks_with_worklogs: &f.worklogs,
        };
        assert!(hit_rules(&f.transition("todo", "review"), &ctx).is_empty(), "重排后 待处理(1) → 评审中(0) 是往回走，不算跳级");
        assert_eq!(hit_rules(&f.transition("review", "done"), &ctx), vec!["H7"], "重排后 评审中(0) → 已完成(3) 跳过了两步");
    }
}
