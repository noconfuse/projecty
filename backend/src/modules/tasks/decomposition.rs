//! 拆需求计划：AI 拆解先产出结构化计划（预览态），人在拆解图上改完再确认落库。
//!
//! 需求单本身是**展示根节点**，不作为任务落库 —— 后端仍然只有「任务 → 子任务」两层。
//! 计划里的 `local_id` 只在本次计划内有效，确认时映射成真实 task_key；依赖边在
//! 所有任务创建完之后再连，避免指向还不存在的任务。
//!
//! 创建走既有的 create_project_task / create_subtask / add_dependency，
//! 负责人直接写在创建请求里（新建任务不是 L2 高危变更；更新已存在任务的
//! assignee_id 才需要 pending_change 审批）。整批带 client_request_id 幂等键，
//! 中断后重试不会生成第二套任务。

use std::collections::{HashMap, HashSet};

use rust_decimal::Decimal;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::http::extractors::CurrentUser;

use super::service::{
    AddDependencyRequest, AddLabelRequest, CreateTaskRequest, TaskError, TaskView,
    add_dependency, add_task_label, create_project_task, create_subtask, find_project,
    validate_period_ids,
};

/// 计划里的一个节点：落库后对应一个任务或子任务。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecompositionNode {
    /// 计划内临时 id，例如 `n1`。只在本次计划内唯一。
    pub local_id: String,
    /// 父节点 local_id。空 = 一级任务；非空 = 子任务。
    /// 子任务不能再有子任务（沿用后端两层硬规则）。
    #[serde(default)]
    pub parent_local_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub task_type: Option<String>,
    /// 建议负责人。人在图上改完再确认，确认时直接写进新建任务。
    #[serde(default)]
    pub assignee_id: Option<Uuid>,
    #[serde(default)]
    pub reviewer_id: Option<Uuid>,
    /// 一级任务的周期 UUID（来自 list_periods）。留空 = 待办池（合法，不进任何周期）；
    /// 要进 Sprint 才传。以前这里写死空数组 + 后端硬要求非空 ⇒ 有 Sprint 的项目整批确认必 400。
    /// 子任务不需要也不能单独设周期 —— 它们跟随父任务（见下方 confirm 与 service 的规则）。
    #[serde(default)]
    pub period_ids: Vec<Uuid>,
    #[serde(default)]
    pub estimated_hours: Option<Decimal>,
    /// AI 为什么拆出这个节点，展示在图上供人判断。
    #[serde(default)]
    pub reason: Option<String>,
    /// 依赖的其它节点 local_id（完成到开始的门槛，不表达父子）。
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// 一份拆解计划。需求单是展示根节点，不落库。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecompositionPlan {
    pub requirement: String,
    #[serde(default)]
    pub nodes: Vec<DecompositionNode>,
}

#[derive(Debug, Serialize)]
pub struct ValidateResponse {
    pub ok: bool,
    pub node_count: usize,
    pub edge_count: usize,
    pub depth: usize,
}

#[derive(Debug, Deserialize)]
pub struct ConfirmRequest {
    pub plan: DecompositionPlan,
    /// 整批幂等键：第 i 个节点的 client_request_id = `{key}:拆:{i}`，
    /// 重试时撞唯一索引直接 409，不会生成第二套。
    #[serde(default)]
    pub client_request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ConfirmResponse {
    pub label: String,
    pub tasks: Vec<TaskView>,
}

const MAX_NODES: usize = 50;

/// 纯函数校验：引用完整性、两层深度、依赖无环、基础长度。
/// 不查数据库 —— 成员是否合法由 create_project_task 既有校验负责。
pub fn validate(plan: &DecompositionPlan) -> Result<ValidateResponse, TaskError> {
    let requirement = plan.requirement.trim();
    if requirement.is_empty() || requirement.chars().count() > 100 {
        return Err(TaskError::InvalidInput("需求标题必填且不超过 100 字".to_owned()));
    }
    if plan.nodes.is_empty() {
        return Err(TaskError::InvalidInput("拆解计划至少要有 1 个节点".to_owned()));
    }
    if plan.nodes.len() > MAX_NODES {
        return Err(TaskError::InvalidInput(format!(
            "一次最多确认 {MAX_NODES} 个节点，当前 {} 个",
            plan.nodes.len()
        )));
    }

    let mut ids: HashSet<&str> = HashSet::with_capacity(plan.nodes.len());
    for node in &plan.nodes {
        let id = node.local_id.trim();
        if id.is_empty() || id.chars().count() > 40 {
            return Err(TaskError::InvalidInput("节点 id 必填且不超过 40 字".to_owned()));
        }
        if !ids.insert(id) {
            return Err(TaskError::InvalidInput(format!("节点 id 重复：{id}")));
        }
        let title = node.title.trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(TaskError::InvalidInput(format!("节点 {id} 的标题必填且不超过 200 字")));
        }
        if node.reason.as_deref().is_some_and(|r| r.chars().count() > 500) {
            return Err(TaskError::InvalidInput(format!("节点 {id} 的拆解理由不能超过 500 字")));
        }
    }

    let mut edge_count = 0usize;
    let mut depends: HashMap<String, Vec<String>> = HashMap::with_capacity(plan.nodes.len());

    for node in &plan.nodes {
        let id = node.local_id.trim();
        let mut deps: Vec<String> = Vec::with_capacity(node.depends_on.len());
        for dep in &node.depends_on {
            let dep = dep.trim();
            if dep == id {
                return Err(TaskError::InvalidInput(format!("节点 {id} 不能依赖自己")));
            }
            if !ids.contains(dep) {
                return Err(TaskError::InvalidInput(format!("节点 {id} 依赖了不存在的节点 {dep}")));
            }
            if !deps.iter().any(|d| d == dep) {
                deps.push(dep.to_owned());
            }
        }
        edge_count += deps.len();
        depends.insert(id.to_owned(), deps);

        if let Some(parent) = node.parent_local_id.as_deref() {
            let parent = parent.trim();
            if parent == id {
                return Err(TaskError::InvalidInput(format!("节点 {id} 不能是自己的父节点")));
            }
            if !ids.contains(parent) {
                return Err(TaskError::InvalidInput(format!("节点 {id} 的父节点 {parent} 不存在")));
            }
            // 子任务不能再当别人的父任务：统一在下面按 parent 链判深度。
        }
    }

    // 父子深度：沿 parent 链走到根，最多两层（root + 一层子任务）。
    let parent_of: HashMap<&str, &str> = plan
        .nodes
        .iter()
        .filter_map(|n| {
            n.parent_local_id
                .as_deref()
                .map(|p| (n.local_id.trim(), p.trim()))
        })
        .collect();
    let mut max_depth = 1usize;
    for node in &plan.nodes {
        let mut cur = node.local_id.trim();
        let mut depth = 1usize;
        let mut seen: HashSet<&str> = HashSet::new();
        while let Some(parent) = parent_of.get(cur) {
            if !seen.insert(cur) {
                return Err(TaskError::InvalidInput("父子关系出现环".to_owned()));
            }
            depth += 1;
            cur = parent;
        }
        if depth > 2 {
            return Err(TaskError::InvalidInput(format!(
                "节点 {} 超过两层任务树：子任务不能再有子任务",
                node.local_id.trim()
            )));
        }
        max_depth = max_depth.max(depth);
    }

    // 依赖环检测（DFS 三色）。父子边不参与，依赖是独立的 DAG。
    let mut color: HashMap<String, u8> = HashMap::with_capacity(plan.nodes.len());
    fn visit(
        id: &str,
        depends: &HashMap<String, Vec<String>>,
        color: &mut HashMap<String, u8>,
    ) -> Result<(), TaskError> {
        match color.get(id).copied().unwrap_or(0) {
            1 => return Err(TaskError::InvalidInput(format!("依赖出现环，涉及节点 {id}"))),
            2 => return Ok(()),
            _ => {}
        }
        color.insert(id.to_owned(), 1);
        if let Some(next) = depends.get(id) {
            for dep in next {
                visit(dep, depends, color)?;
            }
        }
        color.insert(id.to_owned(), 2);
        Ok(())
    }
    for node in &plan.nodes {
        visit(node.local_id.trim(), &depends, &mut color)?;
    }

    Ok(ValidateResponse {
        ok: true,
        node_count: plan.nodes.len(),
        edge_count,
        depth: max_depth,
    })
}

pub fn label_for(requirement: &str) -> String {
    let prefix: String = requirement
        .trim()
        .chars()
        .take(30)
        .map(|c| if c == '·' || c == ':' || c == '\n' { '_' } else { c })
        .collect();
    format!("拆:{prefix}")
}

/// 按计划批量落库。先建根任务，再建子任务，最后连依赖和标签。
/// 每步沿用既有 service（校验、审计、通知都在那里），中断后凭幂等键重试。
pub async fn confirm(
    db: &DatabaseConnection,
    current_user: &CurrentUser,
    project_key: &str,
    request: ConfirmRequest,
) -> Result<ConfirmResponse, TaskError> {
    validate(&request.plan)?;
    let label = label_for(&request.plan.requirement);

    // 周期全量预检：每条 create_task 自带事务，边建边校验会让第 N 个节点失败时前 N-1 个
    // 已经落库（人还得先收拾半批任务）。空 period_ids 是合法的待办池，只需校验非空的那批
    // 是否存在 / 属于本项目 / 未关闭；子任务跟随父任务，不在这里判。
    let project = find_project(db, project_key).await?;
    let none: HashSet<Uuid> = HashSet::new();
    for (index, node) in request.plan.nodes.iter().enumerate() {
        if node.parent_local_id.is_some() || node.period_ids.is_empty() {
            continue;
        }
        validate_period_ids(db, project.id, &none, &node.period_ids)
            .await
            .map_err(|e| {
                TaskError::InvalidInput(format!(
                    "第 {} 个节点「{}」的周期不合法：{e}",
                    index + 1,
                    node.title
                ))
            })?;
    }

    let mut created: Vec<(String, TaskView)> = Vec::with_capacity(request.plan.nodes.len());

    // 根任务先行：子任务创建时要能拿到父 task_key。
    for (index, node) in request.plan.nodes.iter().enumerate() {
        if node.parent_local_id.is_some() {
            continue;
        }
        let view = create_project_task(
            db,
            current_user,
            project_key,
            CreateTaskRequest {
                title: node.title.trim().to_owned(),
                description: node.description.clone(),
                priority: None,
                task_type: node.task_type.clone(),
                status_id: None,
                assignee_id: node.assignee_id,
                reviewer_id: node.reviewer_id,
                start_at: None,
                due_at: None,
                parent_task_id: None,
                milestone_id: None,
                estimated_hours: node.estimated_hours,
                // 一级任务把计划里带的周期原样交给 service；没开周期的项目传空也不会报错。
                period_ids: node.period_ids.clone(),
                client_request_id: request.client_request_id.as_ref().map(|id| format!("{id}:拆:{index}")),
            },
        )
        .await?;
        created.push((node.local_id.trim().to_owned(), view));
    }

    let parent_keys: HashMap<String, String> = created
        .iter()
        .map(|(id, view)| (id.clone(), view.task_key.clone()))
        .collect();

    for (index, node) in request.plan.nodes.iter().enumerate() {
        let Some(parent) = node.parent_local_id.as_deref() else {
            continue;
        };
        let parent_key = parent_keys
            .get(parent.trim())
            .cloned()
            .ok_or_else(|| TaskError::InvalidInput(format!("父节点 {} 尚未创建", parent)))?;
        let view = create_subtask(
            db,
            current_user,
            &parent_key,
            CreateTaskRequest {
                title: node.title.trim().to_owned(),
                description: node.description.clone(),
                priority: None,
                task_type: node.task_type.clone(),
                status_id: None,
                assignee_id: node.assignee_id,
                reviewer_id: node.reviewer_id,
                start_at: None,
                due_at: None,
                parent_task_id: None,
                milestone_id: None,
                estimated_hours: node.estimated_hours,
                period_ids: Vec::new(),
                client_request_id: request.client_request_id.as_ref().map(|id| format!("{id}:拆:{index}")),
            },
        )
        .await?;
        created.push((node.local_id.trim().to_owned(), view));
    }

    let by_local: HashMap<&str, &TaskView> = created
        .iter()
        .map(|(id, view)| (id.as_str(), view))
        .collect();
    let key_of = |local: &str| -> Result<String, TaskError> {
        by_local
            .get(local.trim())
            .map(|v| v.task_key.clone())
            .ok_or_else(|| TaskError::InvalidInput(format!("节点 {} 未创建", local)))
    };

    for node in &request.plan.nodes {
        let task_key = key_of(&node.local_id)?;
        for dep in &node.depends_on {
            add_dependency(
                db,
                current_user,
                &task_key,
                AddDependencyRequest {
                    depends_on_task_key: key_of(dep)?,
                },
            )
            .await?;
        }
        add_task_label(
            db,
            current_user,
            &task_key,
            AddLabelRequest { name: label.clone() },
        )
        .await?;
    }

    Ok(ConfirmResponse {
        label,
        tasks: created.into_iter().map(|(_, view)| view).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, parent: Option<&str>, deps: &[&str]) -> DecompositionNode {
        DecompositionNode {
            local_id: id.to_owned(),
            parent_local_id: parent.map(str::to_owned),
            title: format!("任务 {id}"),
            description: None,
            task_type: None,
            assignee_id: None,
            reviewer_id: None,
            period_ids: Vec::new(),
            estimated_hours: None,
            reason: None,
            depends_on: deps.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn plan(nodes: Vec<DecompositionNode>) -> DecompositionPlan {
        DecompositionPlan {
            requirement: "做一个导出功能".to_owned(),
            nodes,
        }
    }

    #[test]
    fn period_ids_round_trip_and_old_plans_still_parse() {
        // 空周期合法（待办池），但要校验非空的那些确实存在且未关闭。
        // 这个字段是 plan → confirm 的唯一通道，别在反序列化这一层把它丢了。
        let with = serde_json::json!({
            "requirement": "一次拆解",
            "nodes": [{
                "local_id": "n1",
                "title": "任务",
                "period_ids": ["f0f8fad5-bd9b-4617-9b29-ffecba83f4e7"]
            }]
        });
        let parsed: DecompositionPlan = serde_json::from_value(with).unwrap();
        assert_eq!(parsed.nodes[0].period_ids.len(), 1);
        assert_eq!(
            serde_json::to_value(&parsed).unwrap()["nodes"][0]["period_ids"][0],
            json!("f0f8fad5-bd9b-4617-9b29-ffecba83f4e7")
        );
        // 老计划没有这个字段也能读（serde default）
        let old: DecompositionPlan = serde_json::from_value(serde_json::json!({
            "requirement": "老计划", "nodes": [{"local_id": "n1", "title": "任务"}]
        }))
        .unwrap();
        assert!(old.nodes[0].period_ids.is_empty());
    }

    #[test]
    fn valid_two_level_plan_is_accepted() {
        let result = validate(&plan(vec![
            node("n1", None, &[]),
            node("n2", None, &["n1"]),
            node("n3", Some("n1"), &[]),
        ]))
        .unwrap();
        assert_eq!(result.node_count, 3);
        assert_eq!(result.edge_count, 1);
        assert_eq!(result.depth, 2);
    }

    #[test]
    fn third_level_is_rejected() {
        let error = validate(&plan(vec![
            node("n1", None, &[]),
            node("n2", Some("n1"), &[]),
            node("n3", Some("n2"), &[]),
        ]))
        .unwrap_err();
        assert!(error.to_string().contains("两层"));
    }

    #[test]
    fn dependency_cycle_is_rejected() {
        let error = validate(&plan(vec![
            node("n1", None, &["n2"]),
            node("n2", None, &["n1"]),
        ]))
        .unwrap_err();
        assert!(error.to_string().contains("环"));
    }

    #[test]
    fn unknown_reference_is_rejected() {
        let error = validate(&plan(vec![node("n1", None, &["nope"])]))
            .unwrap_err();
        assert!(error.to_string().contains("不存在"));
    }

    #[test]
    fn duplicate_local_id_is_rejected() {
        let error = validate(&plan(vec![node("n1", None, &[]), node("n1", None, &[])]))
            .unwrap_err();
        assert!(error.to_string().contains("重复"));
    }

    #[test]
    fn requirement_node_is_not_a_task() {
        // 需求只是展示根节点：计划里没有它，也不占一层深度。
        let result = validate(&plan(vec![node("n1", None, &[])])).unwrap();
        assert_eq!(result.node_count, 1);
        assert_eq!(result.depth, 1);
    }

    #[test]
    fn label_sanitizes_separators() {
        assert_eq!(label_for("导出:月报·V2"), "拆:导出_月报_V2");
    }
}
