//! 阶段任务链：按内置链模板一键生成「前缀 · 阶段」任务组 + 依赖边（DAG）+ 链标签。
//!
//! 朴捷的设计里「阶段 = 任务」（不是看板列）：一条需求线的各阶段是同一项目里的
//! 一组任务，前置交付完成自动解禁后继。链在这里只是「生成器」而非实体 —— 生成后
//! 任务各自独立流转，链关系只体现在标题前缀 / 阻塞依赖 / 「链:前缀」标签上，
//! 看板聚合、交接单门槛、解禁通知全部复用既有逻辑，零新联动代码。
//!
//! 依赖边表达的是「交付物门槛」而非「工作先后」：例如标准研发链里用例编写
//! 在需求+方案就绪后即可开工（与开发并行），执行验证等用例和可验证版本都齐才开始。

use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::http::extractors::CurrentUser;

use super::service::{AddDependencyRequest, AddLabelRequest, CreateTaskRequest, TaskError, TaskView, add_dependency, add_task_label, create_project_task};

/// 链的一个阶段：生成标题「{前缀} · {suffix}」、类型为 task_type 的任务。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ChainStage {
    pub suffix: &'static str,
    pub task_type: &'static str,
    /// 阶段目标一句话，落进任务描述，演示时一眼看出每棒要干什么。
    pub goal: &'static str,
    /// 依赖的前置阶段下标（DAG）。前置完成自动解禁本阶段并通知；
    /// 空数组 = 源头阶段，链实例化后即可开工。
    pub deps: &'static [usize],
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ChainTemplate {
    pub key: &'static str,
    pub name: &'static str,
    pub stages: &'static [ChainStage],
}

/// 内置链模板。验收链对齐 GOV 演示场景（建设→初验→整改→终验同样是任务而非列）。
pub const CHAIN_TEMPLATES: &[ChainTemplate] = &[
    ChainTemplate {
        // 线性的是交付物门槛，不是工作先后：用例编写在需求+方案就绪后即可开工，
        // 与开发实现并行；执行验证等「用例 + 可验证版本」两边都齐才开始。
        // 一个阶段 = 一个交付物 = 一次评审门；测试的 bug 挂在执行验证任务下，
        // 子任务列表就是测试报告的活证据。
        key: "standard_dev",
        name: "标准研发链",
        stages: &[
            ChainStage {
                suffix: "需求澄清",
                task_type: "feature",
                goal: "澄清需求边界与验收标准，产出需求说明并通过评审。",
                deps: &[],
            },
            ChainStage {
                suffix: "方案设计",
                task_type: "design",
                goal: "完成技术方案设计并通过评审，明确接口、数据与任务拆分。",
                deps: &[0],
            },
            ChainStage {
                suffix: "开发实现",
                task_type: "feature",
                goal: "按方案完成开发与自测，交付可验证版本。",
                deps: &[1],
            },
            ChainStage {
                suffix: "用例编写",
                task_type: "feature",
                goal: "按需求与方案编写测试用例并通过用例评审，产出用例集。需求/方案就绪后即可开工，不必等开发完成。",
                deps: &[0, 1],
            },
            ChainStage {
                suffix: "执行验证",
                task_type: "feature",
                goal: "按用例集执行验证，bug 提为本任务的子任务并跟踪至关闭，输出测试报告并通过评审。",
                deps: &[2, 3],
            },
        ],
    },
    ChainTemplate {
        key: "acceptance",
        name: "验收链",
        stages: &[
            ChainStage {
                suffix: "建设",
                task_type: "feature",
                goal: "完成合同范围内建设内容，具备初验条件。",
                deps: &[],
            },
            ChainStage {
                suffix: "初验",
                task_type: "feature",
                goal: "组织初步验收，形成问题清单。",
                deps: &[0],
            },
            ChainStage {
                suffix: "整改",
                task_type: "improvement",
                goal: "按初验问题清单逐项整改并复测。",
                deps: &[1],
            },
            ChainStage {
                suffix: "终验",
                task_type: "feature",
                goal: "完成最终验收与移交。",
                deps: &[2],
            },
        ],
    },
    ChainTemplate {
        // NPI（新产品导入）是硬件/制造行业的标准阶段门流程：EVT/DVT/PVT/SOP 四阶段
        // 全球通用，每阶段 Exit Criteria 签收后才能进下一阶段（stage-gate），
        // 对应到产品上就是「进下一阶段需交接单」+「完工签字权在评审/经理」。
        key: "npi",
        name: "NPI 试产链",
        stages: &[
            ChainStage {
                suffix: "EVT",
                task_type: "feature",
                goal: "工程验证：图纸→实物样板，验证设计可行性，输出 EVT 测试报告。",
                deps: &[],
            },
            ChainStage {
                suffix: "DVT",
                task_type: "design",
                goal: "设计验证：冻结设计，验证可制造性与装配工艺，输出 DVT 报告与试产资料包。",
                deps: &[0],
            },
            ChainStage {
                suffix: "PVT",
                task_type: "feature",
                goal: "生产验证：真实产线小批量试产，验证良率与工艺稳定性，输出 PVT 报告。",
                deps: &[1],
            },
            ChainStage {
                suffix: "SOP",
                task_type: "feature",
                goal: "量产放行：正式量产爬坡，完成产线交接。",
                deps: &[2],
            },
        ],
    },
];

pub fn list_chain_templates() -> &'static [ChainTemplate] {
    CHAIN_TEMPLATES
}

#[derive(Debug, Deserialize)]
pub struct InstantiateChainRequest {
    /// 链模板 key（见 CHAIN_TEMPLATES）。
    pub template: String,
    /// 需求线前缀：任务标题 = 「{前缀} · {阶段}」，链标签 = 「链:{前缀}」。
    pub title_prefix: String,
    pub milestone_id: Option<Uuid>,
    #[serde(default)]
    pub period_ids: Vec<Uuid>,
    /// 统一负责人/评审人（可空，生成后逐阶段再调）。
    pub assignee_id: Option<Uuid>,
    pub reviewer_id: Option<Uuid>,
    /// 整链幂等键：第 i 个任务的 client_request_id = 「{key}:链:{i}」，
    /// 重试/重放时首任务即 409 冲突（报出已建 task_key），而不是再生成一串重复链。
    #[serde(default)]
    pub client_request_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InstantiateChainResponse {
    pub chain_label: String,
    pub tasks: Vec<TaskView>,
}

pub async fn instantiate_task_chain(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: InstantiateChainRequest) -> Result<InstantiateChainResponse, TaskError> {
    let template = CHAIN_TEMPLATES.iter().find(|t| t.key == request.template).ok_or_else(|| {
        TaskError::InvalidInput(format!(
            "未知链模板「{}」，可用：{}",
            request.template,
            CHAIN_TEMPLATES.iter().map(|t| t.key).collect::<Vec<_>>().join("/")
        ))
    })?;
    let prefix = request.title_prefix.trim();
    if prefix.is_empty() || prefix.chars().count() > 60 {
        return Err(TaskError::InvalidInput("需求线前缀必填且不超过 60 字".to_owned()));
    }
    // 前缀带「·」或「:」会把标题/标签的解析语义搅浑，直接拒。
    if prefix.contains('·') || prefix.contains(':') || prefix.contains(':') {
        return Err(TaskError::InvalidInput("前缀不能包含「·」或「:」".to_owned()));
    }

    let chain_label = format!("链:{prefix}");
    let stage_total = template.stages.len();
    let mut created = Vec::with_capacity(stage_total);
    // 逐阶段创建（单任务内部各自事务）。项目/周期/里程碑等校验在首任务即完成，
    // 后续任务参数同构，中途失败留下的也是合法任务，可正常删除。
    for (index, stage) in template.stages.iter().enumerate() {
        let view = create_project_task(
            db,
            current_user,
            project_key,
            CreateTaskRequest {
                title: format!("{prefix} · {}", stage.suffix),
                description: Some(format!("{}（阶段链「{}」{}/{}）", stage.goal, template.name, index + 1, stage_total)),
                priority: None,
                task_type: Some(stage.task_type.to_owned()),
                status_id: None,
                assignee_id: request.assignee_id,
                reviewer_id: request.reviewer_id,
                start_at: None,
                due_at: None,
                parent_task_id: None,
                milestone_id: request.milestone_id,
                estimated_hours: None,
                period_ids: request.period_ids.clone(),
                client_request_id: request.client_request_id.as_ref().map(|id| format!("{id}:链:{index}")),
            },
        )
        .await?;
        created.push(view);
    }

    // 按 deps 连依赖边（DAG，不一定是线性链）：前置完成自动解禁并通知
    // （复用既有 notify_unblocked）。下标合法性由模板定义保证（静态数组）。
    for (index, stage) in template.stages.iter().enumerate() {
        for &dep in stage.deps {
            add_dependency(
                db,
                current_user,
                &created[index].task_key,
                AddDependencyRequest {
                    depends_on_task_key: created[dep].task_key.clone(),
                },
            )
            .await?;
        }
    }

    // 链标签：看板/列表按「链:前缀」一筛就是整条需求线。
    for task in &created {
        add_task_label(db, current_user, &task.task_key, AddLabelRequest { name: chain_label.clone() }).await?;
    }

    Ok(InstantiateChainResponse { chain_label, tasks: created })
}
