//! 项目模板：把项目的 statuses / labels / custom_field_definitions / transition_rules /
//! milestones 快照成模板，创建项目时可从模板展开。
//!
//! 事务切分：项目本体 + statuses/labels/custom_fields/规则/里程碑在一个主事务内
//! （同性质的项目配置，要么全成要么全不成）；初始文档与任务链在主事务提交后降级执行
//! （wiki / chain 内部各自带事务，进不了主事务），失败只进 warnings 不阻断建项目
//! —— 骨架是增强不是门槛。
use chrono::{DateTime, Utc};
use projecty_entity::{custom_field_definitions, labels, milestones, project_members, project_statuses, project_templates, project_transition_rules, projects};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{application::authz, http::extractors::CurrentUser};

#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("项目不存在")]
    ProjectNotFound,
    #[error("模板不存在")]
    TemplateNotFound,
    #[error("没有操作权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

// —— 请求 / 响应 ——

#[derive(Debug, Deserialize)]
pub struct CreateTemplateRequest {
    pub name: String,
    pub description: Option<String>,
    pub config: Option<TemplateConfig>,
}

#[derive(Debug, Deserialize)]
pub struct SaveFromProjectRequest {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ApplyTemplateRequest {
    pub name: String,
    pub project_key: String,
    pub description: Option<String>,
    pub primary_department_id: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct TemplateConfig {
    pub statuses: Vec<TemplateStatus>,
    pub labels: Vec<String>,
    pub custom_fields: Vec<TemplateCustomField>,
    /// 阶段门规则（对应 project_transition_rules，None = 通配）
    #[serde(default)]
    pub transition_rules: Vec<TemplateTransitionRule>,
    /// 推荐的阶段链（key 对应 tasks::chain::CHAIN_TEMPLATES）。
    /// ⚠️ 仅声明「这个行业推荐什么链」，apply **不自动实例化**——链的语义单位是
    /// 一条需求线（「用户登录 · 需求→方案→研发→测试」），建项目时没有需求线可谈，
    /// 自动塞一条项目级架空链只是噪音。用户在任务页「阶段链」入口按需生成。
    #[serde(default)]
    pub chains: Vec<TemplateChain>,
    /// 初始文档骨架（标题 + markdown 正文）
    #[serde(default)]
    pub initial_docs: Vec<TemplateDoc>,
    /// 里程碑名字（节点刻度只有名字，日期属具体项目不沉淀）
    #[serde(default)]
    pub milestones: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TemplateTransitionRule {
    pub from_category: Option<String>,
    pub to_category: Option<String>,
    pub project_role: Option<String>,
    pub task_relation: Option<String>,
    pub action: String,
    pub priority: i32,
    /// None = 全任务类型
    pub task_types: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TemplateChain {
    pub template_key: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TemplateDoc {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TemplateStatus {
    pub name: String,
    pub category: String,
    pub sort_order: i32,
    pub is_default: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TemplateCustomField {
    pub field_key: String,
    pub field_name: String,
    pub field_type: String,
    pub options: Option<Value>,
    pub default_value: Option<Value>,
    pub is_required: bool,
    pub sort_order: i32,
}

#[derive(Debug, Serialize)]
pub struct TemplateView {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub is_builtin: bool,
    pub owner_user_id: Option<Uuid>,
    pub config: TemplateConfig,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// —— 辅助 ————

async fn find_project(db: &DatabaseConnection, project_key: &str) -> Result<projects::Model, TemplateError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TemplateError::ProjectNotFound)
}

/// 项目级管理闸门:判定统一走 `authz`,本模块只负责把错误映射成 `TemplateError`。
async fn require_manager(db: &DatabaseConnection, u: &CurrentUser, project_id: Uuid) -> Result<(), TemplateError> {
    let role = authz::effective_project_role(db, u.system_role, u.user_id, project_id).await?;
    authz::require_project_manager(role).map_err(|_| TemplateError::Forbidden)
}

// —— 模板 CRUD ————

pub async fn list(db: &DatabaseConnection, _u: &CurrentUser) -> Result<Vec<TemplateView>, TemplateError> {
    let rows = project_templates::Entity::find()
        .filter(project_templates::Column::DeletedAt.is_null())
        .order_by_desc(project_templates::Column::IsBuiltin)
        .order_by_asc(project_templates::Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn create(db: &DatabaseConnection, u: &CurrentUser, req: CreateTemplateRequest) -> Result<TemplateView, TemplateError> {
    let config = req.config.unwrap_or_else(default_config);
    let now = Utc::now();
    let model = project_templates::ActiveModel {
        id: Set(Uuid::now_v7()),
        name: Set(req.name),
        description: Set(req.description),
        is_builtin: Set(false),
        owner_user_id: Set(Some(u.user_id)),
        config: Set(serde_json::to_value(&config).unwrap_or(Value::Null)),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(db)
    .await?;
    Ok(model.into())
}

pub async fn get(db: &DatabaseConnection, _u: &CurrentUser, id: Uuid) -> Result<TemplateView, TemplateError> {
    let row = project_templates::Entity::find_by_id(id)
        .filter(project_templates::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TemplateError::TemplateNotFound)?;
    Ok(row.into())
}

pub async fn delete(db: &DatabaseConnection, u: &CurrentUser, id: Uuid) -> Result<(), TemplateError> {
    let row = project_templates::Entity::find_by_id(id)
        .filter(project_templates::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TemplateError::TemplateNotFound)?;

    if row.is_builtin {
        return Err(TemplateError::InvalidInput("内置模板不可删除".into()));
    }
    if row.owner_user_id != Some(u.user_id) {
        return Err(TemplateError::Forbidden);
    }

    let now = Utc::now();
    let mut am: project_templates::ActiveModel = row.into();
    am.deleted_at = Set(Some(now));
    am.deleted_by = Set(Some(u.user_id));
    am.delete_reason = Set(Some("manual".into()));
    am.updated_at = Set(now);
    am.save(db).await?;
    Ok(())
}

// —— 从项目创建模板 ————

pub async fn save_from_project(db: &DatabaseConnection, u: &CurrentUser, project_key: &str, req: SaveFromProjectRequest) -> Result<TemplateView, TemplateError> {
    let project = find_project(db, project_key).await?;

    // 快照的是项目的**配置**（状态列 / 标签 / 自定义字段定义），属项目管理动作：
    // 与设置页其它写操作（编辑项目 / 归档 / 逻辑删除）同门槛，Manager+。
    //
    // ⚠️ 2026-10-04 之前这里**完全没有鉴权**：任何登录用户只要知道 project_key，
    // 就能把任意项目存成模板，从而读走它的状态列、标签、自定义字段定义。
    require_manager(db, u, project.id).await?;

    let statuses = project_statuses::Entity::find()
        .filter(project_statuses::Column::ProjectId.eq(project.id))
        .order_by_asc(project_statuses::Column::SortOrder)
        .all(db)
        .await?
        .into_iter()
        .map(|s| TemplateStatus {
            name: s.name,
            category: s.category,
            sort_order: s.sort_order,
            is_default: s.is_default,
        })
        .collect();

    let label_names = labels::Entity::find()
        .filter(labels::Column::ProjectId.eq(project.id))
        .order_by_asc(labels::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(|l| l.name)
        .collect();

    let custom_fields = custom_field_definitions::Entity::find()
        .filter(custom_field_definitions::Column::ProjectId.eq(project.id))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .order_by_asc(custom_field_definitions::Column::SortOrder)
        .all(db)
        .await?
        .into_iter()
        .map(|f| TemplateCustomField {
            field_key: f.field_key,
            field_name: f.field_name,
            field_type: f.field_type,
            options: f.options,
            default_value: f.default_value,
            is_required: f.is_required,
            sort_order: f.sort_order,
        })
        .collect();

    // 阶段门规则（项目配置的一部分，与 statuses 同性质）
    let transition_rules = project_transition_rules::Entity::find()
        .filter(project_transition_rules::Column::ProjectId.eq(project.id))
        .order_by_asc(project_transition_rules::Column::Priority)
        .order_by_asc(project_transition_rules::Column::CreatedAt)
        .all(db)
        .await?
        .into_iter()
        .map(|r| TemplateTransitionRule {
            from_category: r.from_category,
            to_category: r.to_category,
            project_role: r.project_role,
            task_relation: r.task_relation,
            action: r.action,
            priority: r.priority,
            task_types: r.task_types,
        })
        .collect();

    // 里程碑只沉淀名字（节点刻度）；日期/负责人属具体项目，不进模板
    let milestone_names = milestones::Entity::find()
        .filter(milestones::Column::ProjectId.eq(project.id))
        .filter(milestones::Column::DeletedAt.is_null())
        .order_by_asc(milestones::Column::CreatedAt)
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.name)
        .collect();

    // ⚠️ 不反推：文档内容、任务链不往模板里存（理念四：骨架 ≠ 数据）。
    // chains / initial_docs 只能由模板作者手写 config 提供。
    let config = TemplateConfig {
        statuses,
        labels: label_names,
        custom_fields,
        transition_rules,
        milestones: milestone_names,
        ..Default::default()
    };

    let now = Utc::now();
    let model = project_templates::ActiveModel {
        id: Set(Uuid::now_v7()),
        name: Set(req.name),
        description: Set(req.description),
        is_builtin: Set(false),
        owner_user_id: Set(Some(u.user_id)),
        config: Set(serde_json::to_value(&config).unwrap_or(Value::Null)),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(db)
    .await?;
    Ok(model.into())
}

// —— 用模板创建项目 ————

/// apply 的结果：项目本体 + 降级区（文档/链）的失败告警。
pub struct ApplyOutcome {
    pub project: projects::Model,
    pub warnings: Vec<String>,
}

pub async fn apply(db: &DatabaseConnection, u: &CurrentUser, template_id: Uuid, req: ApplyTemplateRequest) -> Result<ApplyOutcome, TemplateError> {
    let template = project_templates::Entity::find_by_id(template_id)
        .filter(project_templates::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(TemplateError::TemplateNotFound)?;

    let project_key = crate::modules::projects::service::normalize_project_key(req.project_key).map_err(|e| TemplateError::InvalidInput(e.to_string()))?;

    let config: TemplateConfig = serde_json::from_value(template.config).map_err(|e| TemplateError::InvalidInput(format!("模板配置格式错误: {e}")))?;

    // 「主责部门」要落成真实授权 ⇒ 先校验它存在（与 projects::service::create 同口径）。
    // ⚠️ 这一步原先缺着：apply 从来不校验 primary_department_id，写进 projects 也不会报错
    // （那一列没有 FK 约束到 departments 的存活），但下面要插的授权行有 FK ⇒ 不校验就是 500。
    if let Some(department_id) = req.primary_department_id {
        crate::modules::projects::service::ensure_department(db, department_id)
            .await
            .map_err(|e| TemplateError::InvalidInput(e.to_string()))?;
    }

    let now = Utc::now();
    let txn = db.begin().await?;

    // 1. 创建项目
    let project = projects::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_key: Set(project_key.clone()),
        name: Set(req.name),
        description: Set(req.description),
        primary_department_id: Set(req.primary_department_id),
        archived_at: Set(None),
        archived_by: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
        task_number_seed: Set(0),
    }
    .insert(&txn)
    .await
    .map_err(|e| match &e {
        sea_orm::DbErr::Query(err) if err.to_string().contains("duplicate") => TemplateError::InvalidInput(format!("project_key {project_key} 已被占用")),
        _ => TemplateError::Database(e),
    })?;

    // 2. 展开 statuses
    if config.statuses.is_empty() {
        for (sort_order, (name, category, is_default)) in [("待处理", "todo", true), ("进行中", "active", false), ("评审中", "review", false), ("已完成", "done", false)]
            .into_iter()
            .enumerate()
        {
            project_statuses::ActiveModel {
                id: Set(Uuid::now_v7()),
                project_id: Set(project.id),
                name: Set(name.to_owned()),
                category: Set(category.to_owned()),
                sort_order: Set(sort_order as i32),
                is_default: Set(is_default),
                created_at: Set(now),
                updated_at: Set(now),
            }
            .insert(&txn)
            .await?;
        }
    } else {
        for s in &config.statuses {
            project_statuses::ActiveModel {
                id: Set(Uuid::now_v7()),
                project_id: Set(project.id),
                name: Set(s.name.clone()),
                category: Set(s.category.clone()),
                sort_order: Set(s.sort_order),
                is_default: Set(s.is_default),
                created_at: Set(now),
                updated_at: Set(now),
            }
            .insert(&txn)
            .await?;
        }
    }

    // 3. 展开 labels
    for label_name in &config.labels {
        labels::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            name: Set(label_name.clone()),
            created_at: Set(now),
        }
        .insert(&txn)
        .await?;
    }

    // 4. 展开 custom_field_definitions
    for f in &config.custom_fields {
        custom_field_definitions::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            field_key: Set(f.field_key.clone()),
            field_name: Set(f.field_name.clone()),
            field_type: Set(f.field_type.clone()),
            options: Set(f.options.clone()),
            default_value: Set(f.default_value.clone()),
            is_required: Set(f.is_required),
            sort_order: Set(f.sort_order),
            created_at: Set(now),
            updated_at: Set(now),
            deleted_at: Set(None),
            deleted_by: Set(None),
            delete_reason: Set(None),
        }
        .insert(&txn)
        .await?;
    }

    // 5. 展开阶段门规则（与 statuses 同性质的项目配置 ⇒ 同事务，要么全成要么全不成）
    for r in &config.transition_rules {
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(r.from_category.clone()),
            to_category: Set(r.to_category.clone()),
            project_role: Set(r.project_role.clone()),
            task_relation: Set(r.task_relation.clone()),
            action: Set(r.action.clone()),
            priority: Set(r.priority),
            task_types: Set(r.task_types.clone()),
            created_at: Set(now),
        }
        .insert(&txn)
        .await?;
    }

    // 6. 展开里程碑（节点刻度只有名字；日期/负责人属具体项目，留空）
    for name in &config.milestones {
        milestones::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            name: Set(name.clone()),
            due_date: Set(None),
            owner_user_id: Set(None),
            is_reached: Set(false),
            created_at: Set(now),
            updated_at: Set(now),
            deleted_at: Set(None),
            deleted_by: Set(None),
            delete_reason: Set(None),
        }
        .insert(&txn)
        .await?;
    }

    // 7. 把当前用户加为 manager
    project_members::ActiveModel {
        project_id: Set(project.id),
        user_id: Set(u.user_id),
        role: Set("manager".to_owned()),
        created_at: Set(now),
        revoked_at: Set(None),
    }
    .insert(&txn)
    .await?;

    // 「主责部门」落成一条真实的部门授权（与 projects::service::create 同口径）
    crate::modules::projects::service::seed_primary_department_grant(&txn, project.id, req.primary_department_id, now)
        .await
        .map_err(TemplateError::Database)?;

    // 审计：与正常创建项目同 module×action（project/create），风险规则一处配置两处覆盖。
    // ⚠️ module 曾误写成 "projects"（复数），与 write_project_log 的 "project" 分裂 ——
    //    已归一，存量由迁移 m20261004_000055 刷回。别再写成复数。
    write_template_apply_log(&txn, u, &project, template_id, &template.name, now).await?;

    txn.commit().await?;

    // —— 降级区（提交后）：初始文档。wiki 创建内部自带事务，进不了主事务；
    // 失败只收集 warnings，不阻断建项目（骨架是增强不是门槛，项目本体已经成立）。
    // 链不在此实例化：链的语义单位是一条需求线，建项目时没有可谈——见 TemplateConfig.chains 注释。
    let mut warnings: Vec<String> = Vec::new();

    for doc in &config.initial_docs {
        if let Err(e) = crate::modules::wiki::service::create(
            db,
            u,
            crate::modules::wiki::service::CreateWikiInput {
                scope: "project".to_owned(),
                scope_id: Some(project.id),
                kind: "markdown".to_owned(),
                title: doc.title.clone(),
                source: Some(doc.content.clone()),
                visibility: None,
                folder_id: None,
            },
        )
        .await
        {
            warnings.push(format!("初始文档《{}》创建失败：{e}", doc.title));
        }
    }

    Ok(ApplyOutcome { project, warnings })
}

/// 模板建项目的审计日志（docs/13 L-6.3）：整项目展开必须与日志同事务，否则 agent 可反复建项目不留痕。
async fn write_template_apply_log(
    txn: &sea_orm::DatabaseTransaction,
    actor: &CurrentUser,
    project: &projects::Model,
    template_id: Uuid,
    template_name: &str,
    _now: DateTime<Utc>,
) -> Result<(), TemplateError> {
    crate::modules::audit::writer::insert(
        txn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "project",
            action: "create".to_owned(),
            project_id: Some(project.id),
            task_id: None,
            target_type: "project".to_owned(),
            target_id: Some(project.id),
            summary: format!("从模板「{template_name}」创建项目 {}", project.project_key),
            diff: Some(json!({ "template_id": template_id, "template_name": template_name, "project_key": project.project_key, "primary_department_id": project.primary_department_id })),
            snapshot: None,
            output_snapshot: serde_json::to_value(project).ok(),
            result: None,
        },
    )
    .await?;
    Ok(())
}

// —— 默认配置 ————

fn default_config() -> TemplateConfig {
    TemplateConfig {
        statuses: vec![
            TemplateStatus {
                name: "待处理".into(),
                category: "todo".into(),
                sort_order: 0,
                is_default: true,
            },
            TemplateStatus {
                name: "进行中".into(),
                category: "active".into(),
                sort_order: 1,
                is_default: false,
            },
            TemplateStatus {
                name: "评审中".into(),
                category: "review".into(),
                sort_order: 2,
                is_default: false,
            },
            TemplateStatus {
                name: "已完成".into(),
                category: "done".into(),
                sort_order: 3,
                is_default: false,
            },
        ],
        labels: vec![],
        custom_fields: vec![],
        ..Default::default()
    }
}

// —— 内置行业骨架包 ————

/// 启动时保证内置包就位：**按名字幂等 upsert** —— 存在则刷新 description/config
/// （版本升级内容随二进制走），不存在则插入。
/// 已用旧版配置建出的项目不受影响（apply 展开的是当时的快照）。
pub async fn ensure_builtin_templates(db: &DatabaseConnection) -> Result<(), TemplateError> {
    let now = Utc::now();
    let txn = db.begin().await?;
    for (name, desc, config) in builtin_templates() {
        let existing = project_templates::Entity::find()
            .filter(project_templates::Column::Name.eq(name))
            .filter(project_templates::Column::IsBuiltin.eq(true))
            .filter(project_templates::Column::DeletedAt.is_null())
            .one(&txn)
            .await?;
        let config_value = serde_json::to_value(&config).unwrap_or(Value::Null);
        match existing {
            Some(row) => {
                let mut am: project_templates::ActiveModel = row.into();
                am.description = Set(Some(desc.into()));
                am.config = Set(config_value);
                am.updated_at = Set(now);
                am.save(&txn).await?;
            }
            None => {
                project_templates::ActiveModel {
                    id: Set(Uuid::now_v7()),
                    name: Set(name.into()),
                    description: Set(Some(desc.into())),
                    is_builtin: Set(true),
                    owner_user_id: Set(None),
                    config: Set(config_value),
                    created_at: Set(now),
                    updated_at: Set(now),
                    deleted_at: Set(None),
                    deleted_by: Set(None),
                    delete_reason: Set(None),
                }
                .insert(&txn)
                .await?;
            }
        }
    }
    txn.commit().await?;
    Ok(())
}

/// 通用四列：看板列只承载生命周期（待处理/进行中/评审中/已完成），阶段走任务链。
fn standard_four_statuses() -> Vec<TemplateStatus> {
    [("待处理", "todo", true), ("进行中", "active", false), ("评审中", "review", false), ("已完成", "done", false)]
        .into_iter()
        .enumerate()
        .map(|(sort_order, (name, category, is_default))| TemplateStatus {
            name: name.into(),
            category: category.into(),
            sort_order: sort_order as i32,
            is_default,
        })
        .collect()
}

/// 流转规则基线 —— 与 projects::service 建项目时播种的 5 条 allow/block 保持一致。
/// ⚠️ 模板必须存**完整规则集**（apply 只插模板行、不再补默认规则）：缺了基线，
/// 唯一命中的是兜底 `* -> block(0)`，建任务/流转全被卡死（resolve_transition_rule 找不到放行规则）。
fn baseline_allow_block_rules() -> Vec<TemplateTransitionRule> {
    let r = |role: Option<&str>, relation: Option<&str>, to: Option<&str>, action: &str, priority: i32| TemplateTransitionRule {
        from_category: None,
        to_category: to.map(Into::into),
        project_role: role.map(Into::into),
        task_relation: relation.map(Into::into),
        action: action.into(),
        priority,
        task_types: None,
    };
    vec![
        r(Some("manager"), None, None, "allow", 100),
        r(None, Some("reviewer"), None, "allow", 90),
        r(None, Some("assignee"), Some("done"), "block", 85),
        r(None, Some("assignee"), None, "allow", 80),
        r(None, None, None, "block", 0),
    ]
}

/// 进出「评审中」需交接单两条（存在性开关，不参与 allow/block 优先级竞争；
/// task_types=None 即全类型，Some([...]) 即收窄 —— 收窄版本是**替代**基线全类型语义，不是叠加）。
fn handover_gate_rules(task_types: Option<Vec<String>>) -> Vec<TemplateTransitionRule> {
    let r = |from: Option<&str>, to: Option<&str>, tt: Option<Vec<String>>| TemplateTransitionRule {
        from_category: from.map(Into::into),
        to_category: to.map(Into::into),
        project_role: None,
        task_relation: None,
        action: "require_handover".into(),
        priority: 0,
        task_types: tt,
    };
    vec![r(None, Some("review"), task_types.clone()), r(Some("review"), None, task_types)]
}

/// 内置包内容（docs/22 §7）。理念：列只放生命周期、阶段走链、里程碑只留结果词、
/// 阶段门转 category 级规则、初始文档只沉淀骨架。
fn builtin_templates() -> Vec<(&'static str, &'static str, TemplateConfig)> {
    vec![
        (
            "研发标准流程",
            "适用于软件研发：通用四列 + 标准研发链（需求→方案→研发→测试）+ 评审交接单门槛",
            TemplateConfig {
                statuses: standard_four_statuses(),
                // 类型交给 task_type（缺陷→bug、功能→feature，且交接单门槛挂在 feature 上）；
                // 优先级用 P0-P2 标签表达（看板可见、一键筛选），不再另设 severity 字段重复维护；
                // 技术债没有对应 task_type，作为横切主题标签保留。
                labels: vec!["P0".into(), "P1".into(), "P2".into(), "技术债".into()],
                custom_fields: vec![TemplateCustomField {
                    field_key: "story_points".into(),
                    field_name: "故事点".into(),
                    field_type: "number".into(),
                    options: None,
                    default_value: Some(serde_json::json!(1)),
                    is_required: false,
                    sort_order: 1,
                }],
                // 完整规则集 = 基线 5 条 + 进出评审中需交接单（限 feature 类，替代基线全形态）
                transition_rules: [baseline_allow_block_rules(), handover_gate_rules(Some(vec!["feature".into()]))].concat(),
                chains: vec![TemplateChain { template_key: "standard_dev".into() }],
                // 只放「生命周期单位 = 项目」的文档。发布 Checklist 的单位是「一次发布」
                // （每个迭代都要走一遍，勾完即归档），项目级一份静态文档没有锚点——
                // 它在内置文档模板（doc_templates，「流程」类）里，每次发布前从模板实例化。
                initial_docs: vec![TemplateDoc {
                    title: "项目说明".into(),
                    // 正文不再以 H1 开头——wiki 页面自身已渲染标题，首行 H1 会重复
                    content: "## 背景与目标\n\n## 范围（做什么 / 不做什么）\n\n## 角色与分工\n\n## 里程碑计划\n".into(),
                }],
                milestones: vec!["需求冻结".into(), "联调完成".into(), "发布".into()],
            },
        ),
        (
            "极简看板",
            "仅 3 列：待办 / 进行中 / 完成",
            TemplateConfig {
                statuses: vec![
                    TemplateStatus {
                        name: "待办".into(),
                        category: "todo".into(),
                        sort_order: 0,
                        is_default: true,
                    },
                    TemplateStatus {
                        name: "进行中".into(),
                        category: "active".into(),
                        sort_order: 1,
                        is_default: false,
                    },
                    TemplateStatus {
                        name: "完成".into(),
                        category: "done".into(),
                        sort_order: 2,
                        is_default: false,
                    },
                ],
                // 极简不是裸奔——基线 5 条 allow/block 照带，只是不加任何门槛规则
                transition_rules: baseline_allow_block_rules(),
                ..Default::default()
            },
        ),
        (
            "政企验收项目",
            "适用于政企交付验收：通用四列 + 验收链（建设→初验→整改→终验）+ 交接单与完工门槛",
            TemplateConfig {
                statuses: standard_four_statuses(),
                labels: vec!["验收".into(), "整改".into()],
                // gov 三件套转 category 级规则：
                // ① 进出评审中需交接单（全类型）
                // ② 子任务未完禁转阶段 = 默认行为，不加 allow_incomplete_subtasks 豁免（无需规则行）
                // ③ member 不能完工（viewer 零权限由权限系统保证，无需规则行）
                //    ⚠️ priority 86：必须压过基线 assignee allow(80) 否则放行会赢；
                //    又低于 reviewer allow(90)/manager allow(100)，完工权留在评审人/管理员手里
                transition_rules: [
                    baseline_allow_block_rules(),
                    handover_gate_rules(None),
                    vec![TemplateTransitionRule {
                        from_category: None,
                        to_category: Some("done".into()),
                        project_role: Some("member".into()),
                        task_relation: None,
                        action: "block".into(),
                        priority: 86,
                        task_types: None,
                    }],
                ]
                .concat(),
                chains: vec![TemplateChain { template_key: "acceptance".into() }],
                initial_docs: vec![TemplateDoc {
                    title: "验收方案".into(),
                    // 正文不再以 H1 开头——wiki 页面自身已渲染标题，首行 H1 会重复
                    content: "## 验收依据（合同 / 需求规格说明）\n\n## 验收范围\n\n## 验收标准\n\n## 验收流程（建设 → 初验 → 整改 → 终验）\n\n## 移交清单\n".into(),
                }],
                // 单一结果点：「初验/整改」已以链任务存在，再进里程碑是重复建模（理念二判别规则）
                milestones: vec!["终验通过".into()],
                ..Default::default()
            },
        ),
        (
            "NPI 试产项目",
            "适用于硬件/制造行业新产品导入：通用四列 + NPI 试产链（EVT→DVT→PVT→SOP）+ 阶段门与完工门槛",
            TemplateConfig {
                statuses: standard_four_statuses(),
                labels: vec!["P0".into(), "P1".into(), "P2".into()],
                // NPI 是 stage-gate 流程：每阶段 Exit Criteria 签收后才能进下一阶段。
                // 落地为 category 级规则：① 进出评审中需交接单（全类型，凭测试报告/签收单举证）；
                // ② member 不能完工（完工签字权留在评审人/经理，对应「阶段门由负责人签收」）。
                custom_fields: vec![TemplateCustomField {
                    field_key: "target_yield".into(),
                    field_name: "目标良率 %".into(),
                    field_type: "number".into(),
                    options: None,
                    default_value: Some(serde_json::json!(95)),
                    is_required: false,
                    sort_order: 1,
                }],
                transition_rules: [
                    baseline_allow_block_rules(),
                    handover_gate_rules(None),
                    vec![TemplateTransitionRule {
                        from_category: None,
                        to_category: Some("done".into()),
                        project_role: Some("member".into()),
                        task_relation: None,
                        action: "block".into(),
                        priority: 86,
                        task_types: None,
                    }],
                ]
                .concat(),
                chains: vec![TemplateChain { template_key: "npi".into() }],
                initial_docs: vec![TemplateDoc {
                    title: "试产计划".into(),
                    content: "## 产品与目标（规格 / 目标量产节拍 / 目标良率）\n\n## 里程碑计划（EVT → DVT → PVT → SOP）\n\n## 角色与分工\n\n## 关键风险（器件交期 / 工艺瓶颈 / 供应链）\n".into(),
                }],
                // 单一结果点：EVT/DVT/PVT 已以链任务存在，里程碑只留「SOP 通过」（理念二判别规则）
                milestones: vec!["SOP 通过".into()],
                ..Default::default()
            },
        ),
    ]
}

// —— Into 转换 ————

impl From<project_templates::Model> for TemplateView {
    fn from(m: project_templates::Model) -> Self {
        let config: TemplateConfig = serde_json::from_value(m.config.clone()).unwrap_or_else(|_| default_config());
        TemplateView {
            id: m.id,
            name: m.name,
            description: m.description,
            is_builtin: m.is_builtin,
            owner_user_id: m.owner_user_id,
            config,
            created_at: m.created_at,
            updated_at: m.updated_at,
        }
    }
}
