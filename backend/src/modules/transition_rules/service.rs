//! 项目状态流转规则服务：列表（只读）+ 矩阵策略（唯一写入口，保存时全量重建物化规则）。

use std::collections::HashMap;

use projecty_entity::{project_members, project_transition_rules};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{http::extractors::CurrentUser, modules::tasks::service::user_can_read_project};

#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    #[error("没有该项目的管理权限")]
    Forbidden,
    #[error("不支持的状态类别: {0}")]
    InvalidCategory(String),
    #[error("数据库错误: {0}")]
    Database(#[from] sea_orm::DbErr),
}

/// docs/03 定义的状态类别；m20261109_000091 已把规则表的两个 category CHECK 约束
/// 同步到这五个值（含项目可自定义的「已取消」列）。
/// 应用层先校验一次：枚举再次不同步时给出可读的 400，而不是让 INSERT 撞约束后退化成 500。
const VALID_CATEGORIES: [&str; 5] = ["todo", "active", "review", "done", "canceled"];

#[derive(Debug, Serialize)]
pub struct TransitionRuleView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub from_category: Option<String>,
    pub to_category: Option<String>,
    pub project_role: Option<String>,
    pub task_relation: Option<String>,
    pub action: String,
    pub priority: i32,
}

impl From<project_transition_rules::Model> for TransitionRuleView {
    fn from(m: project_transition_rules::Model) -> Self {
        Self {
            id: m.id,
            project_id: m.project_id,
            from_category: m.from_category,
            to_category: m.to_category,
            project_role: m.project_role,
            task_relation: m.task_relation,
            action: m.action,
            priority: m.priority,
        }
    }
}

/// 列出某个项目的所有流转规则，按 priority DESC 排序
pub async fn list_rules(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<Vec<TransitionRuleView>, RuleError> {
    // 权限检查: 能读这个项目就行
    let can_read = user_can_read_project(db, current_user, project_id).await?;
    if !can_read {
        return Err(RuleError::Forbidden);
    }

    let rules = project_transition_rules::Entity::find()
        .filter(project_transition_rules::Column::ProjectId.eq(project_id))
        .order_by_desc(project_transition_rules::Column::Priority)
        .all(db)
        .await?;

    Ok(rules.into_iter().map(Into::into).collect())
}

async fn ensure_project_manager(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<(), RuleError> {
    // super_admin 自动放行
    if current_user.system_role.is_super_admin() {
        return Ok(());
    }
    // 检查 project_members 里的 role 是否为 manager
    let is_manager = project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project_id))
        .filter(project_members::Column::UserId.eq(current_user.user_id))
        .filter(project_members::Column::Role.eq("manager"))
        .filter(project_members::Column::RevokedAt.is_null())
        .count(db)
        .await?
        > 0;

    if !is_manager {
        return Err(RuleError::Forbidden);
    }
    Ok(())
}

// ───────────────────────── 矩阵策略 ─────────────────────────

#[derive(Debug, Deserialize, Serialize)]
pub struct MatrixPolicyRequest {
    /// 角色维度: key = project_role, value = 能 transition 到的 category 列表
    pub role_to_categories: HashMap<String, Vec<String>>,
    /// 任务关系维度: key = task_relation, value = 能 transition 到的 category 列表
    pub relation_to_categories: HashMap<String, Vec<String>>,
    /// 进出「评审中」是否需要交接单（一个开关统管进/出两条 require_handover 规则）
    #[serde(default)]
    pub require_handover_on_review: bool,
    /// 交接单门槛的适用任务类型：**None = 全部类型**（与历史行为一致）；
    /// Some(列表) 时仅这些 task_type 的任务进/出「评审中」被交接单门槛拦截。
    /// 语义是「交付-验收」，推荐只勾 feature/design 类交付型任务，bug/chore/docs 豁免。
    /// 仅在 require_handover_on_review = true 时有意义；Some(空列表) 按 None 处理，
    /// 避免「门槛开着但对任何类型都不生效」的 misleading 状态。
    #[serde(default)]
    pub handover_task_types: Option<Vec<String>>,
    /// 允许子任务未完成时进「评审中」（默认 false = 门槛开启，与历史硬编码行为一致；
    /// true 时物化一条 allow_incomplete_subtasks 存在性开关规则，主任务可跳过子任务全完成检查）。
    #[serde(default)]
    pub allow_incomplete_subtasks: bool,
}

/// 用矩阵策略替换项目的全部流转规则（先删后插，事务内原子性）
pub async fn apply_matrix_policy(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid, req: MatrixPolicyRequest) -> Result<(), RuleError> {
    ensure_project_manager(db, current_user, project_id).await?;

    // 矩阵按项目实际看板列的 category 生成。先过滤掉规则表不认的类别，
    // 避免整笔事务撞 CHECK 约束后只回一句笼统的「服务暂时不可用」。
    for cats in req.role_to_categories.values().chain(req.relation_to_categories.values()) {
        if let Some(cat) = cats.iter().find(|c| !VALID_CATEGORIES.contains(&c.as_str())) {
            return Err(RuleError::InvalidCategory(cat.clone()));
        }
    }

    let txn = db.begin().await?;

    // Step 1: 删掉该项目所有现有规则
    project_transition_rules::Entity::delete_many()
        .filter(project_transition_rules::Column::ProjectId.eq(project_id))
        .exec(&txn)
        .await?;

    // Step 2: 根据矩阵生成新规则
    let mut new_rules: Vec<project_transition_rules::ActiveModel> = Vec::new();
    let mut priority_counter = 100;

    // 2a. manager 一切放行（priority 100）
    new_rules.push(make_rule(project_id, None, None, Some("manager"), None, "allow", priority_counter));
    priority_counter -= 5;

    // 2b. reviewer 一切放行（priority 95）
    new_rules.push(make_rule(project_id, None, None, None, Some("reviewer"), "allow", priority_counter));
    priority_counter -= 5;

    // 2c. role_to_categories 矩阵
    for role in ["member", "viewer"] {
        if let Some(cats) = req.role_to_categories.get(role) {
            for cat in cats {
                new_rules.push(make_rule(project_id, None, Some(cat), Some(role), None, "allow", priority_counter));
                priority_counter -= 5;
            }
        }
    }

    // 2d. relation_to_categories 矩阵
    for rel in ["assignee", "reporter"] {
        if let Some(cats) = req.relation_to_categories.get(rel) {
            for cat in cats {
                new_rules.push(make_rule(project_id, None, Some(cat), None, Some(rel), "allow", priority_counter));
                priority_counter -= 5;
            }
        }
    }

    // 2e. 兜底 block（priority 0）——必须保留
    new_rules.push(make_rule(project_id, None, None, None, None, "block", 0));

    // 2f. 交接单开关：物化进/出「评审中」两条 require_handover 规则。
    // 它们是存在性开关（resolve_transition_rule 已排除该 action，不参与 allow/block 优先级竞争），
    // priority 固定 0 即可；通配维度 = 所有人进出评审中都被校验，与历史上硬编码的行为一致。
    // task_types 收窄适用类型：None/空 = 全部类型（NULL 列），非空 = 仅这些 task_type 触发门槛。
    if req.require_handover_on_review {
        let task_types = req.handover_task_types.as_ref().filter(|v| !v.is_empty()).cloned();
        let mut rule_in = make_rule(project_id, None, Some("review"), None, None, "require_handover", 0);
        rule_in.task_types = Set(task_types.clone());
        new_rules.push(rule_in);
        let mut rule_out = make_rule(project_id, Some("review"), None, None, None, "require_handover", 0);
        rule_out.task_types = Set(task_types);
        new_rules.push(rule_out);
    }

    // 2g. 子任务门槛开关：勾选 = 物化一条 allow_incomplete_subtasks 规则（进评审方向，
    // 全维度通配 = 对所有人豁免）。同为存在性开关，不参与 allow/block 竞争。
    if req.allow_incomplete_subtasks {
        new_rules.push(make_rule(project_id, None, Some("review"), None, None, "allow_incomplete_subtasks", 0));
    }

    // Step 3: 批量 INSERT
    let mut inserted_count = 0usize;
    for rule in new_rules {
        rule.insert(&txn).await?;
        inserted_count += 1;
    }

    // Step 4: 写 operation_log（事务内，保证原子性）
    crate::modules::audit::writer::insert(
        &txn,
        current_user,
        crate::modules::audit::writer::AuditLogParams {
            module: "transition_rules",
            action: "rule_matrix_apply".to_owned(),
            project_id: Some(project_id),
            task_id: None,
            target_type: "project".to_owned(),
            target_id: Some(project_id),
            summary: format!("应用矩阵策略，重建 {} 条流转规则", inserted_count),
            diff: Some(json!({
                "role_to_categories": req.role_to_categories,
                "relation_to_categories": req.relation_to_categories,
                "require_handover_on_review": req.require_handover_on_review,
                "handover_task_types": req.handover_task_types,
                "allow_incomplete_subtasks": req.allow_incomplete_subtasks,
                "inserted_count": inserted_count,
            })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;

    txn.commit().await?;
    Ok(())
}

/// 读取项目当前规则，推导出矩阵配置（给前端回填用）
pub async fn get_matrix_policy(db: &DatabaseConnection, project_id: Uuid) -> Result<MatrixPolicyRequest, RuleError> {
    let rules = project_transition_rules::Entity::find()
        .filter(project_transition_rules::Column::ProjectId.eq(project_id))
        .all(db)
        .await?;

    let mut policy = MatrixPolicyRequest {
        role_to_categories: HashMap::new(),
        relation_to_categories: HashMap::new(),
        require_handover_on_review: false,
        handover_task_types: None,
        allow_incomplete_subtasks: false,
    };

    // 交接单开关回探：进/出两条 require_handover 规则都存在才算开
    // （只存在一条视为关，避免半开状态误导）。
    let mut has_handover_in = false;
    let mut has_handover_out = false;

    for rule in &rules {
        if rule.action == "allow" {
            if let Some(role) = &rule.project_role
                && let Some(to_cat) = &rule.to_category
            {
                policy.role_to_categories.entry(role.clone()).or_default().push(to_cat.clone());
            }
            if let Some(rel) = &rule.task_relation
                && let Some(to_cat) = &rule.to_category
            {
                policy.relation_to_categories.entry(rel.clone()).or_default().push(to_cat.clone());
            }
        } else if rule.action == "require_handover" {
            if rule.to_category.as_deref() == Some("review") {
                has_handover_in = true;
                // 适用类型以「进」方向规则行为准（apply 时进/出两条写同一份 task_types）
                policy.handover_task_types = rule.task_types.clone();
            }
            if rule.from_category.as_deref() == Some("review") {
                has_handover_out = true;
            }
        } else if rule.action == "allow_incomplete_subtasks" && rule.to_category.as_deref() == Some("review") {
            policy.allow_incomplete_subtasks = true;
        }
    }
    policy.require_handover_on_review = has_handover_in && has_handover_out;

    // 去重 + 排序
    for v in policy.role_to_categories.values_mut() {
        v.sort();
        v.dedup();
    }
    for v in policy.relation_to_categories.values_mut() {
        v.sort();
        v.dedup();
    }

    Ok(policy)
}

fn make_rule(
    project_id: Uuid,
    from_category: Option<&str>,
    to_category: Option<&str>,
    project_role: Option<&str>,
    task_relation: Option<&str>,
    action: &str,
    priority: i32,
) -> project_transition_rules::ActiveModel {
    project_transition_rules::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(project_id),
        from_category: Set(from_category.map(|s| s.to_string())),
        to_category: Set(to_category.map(|s| s.to_string())),
        project_role: Set(project_role.map(|s| s.to_string())),
        task_relation: Set(task_relation.map(|s| s.to_string())),
        action: Set(action.to_string()),
        priority: Set(priority),
        // 默认 NULL = 全部类型通配；require_handover 规则由 apply 处按策略覆盖
        task_types: Set(None),
        created_at: Set(chrono::Utc::now()),
    }
}
