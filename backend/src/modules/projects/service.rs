//! 项目、多负责人、显式成员、部门授权和归档/恢复/逻辑删除的应用服务。

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use projecty_entity::{departments, project_department_grants, project_members, project_repos, project_statuses, project_transition_rules, projects, user_departments, users};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, Statement,
    TransactionTrait, Value,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    application::{authz, optimistic_lock},
    http::extractors::CurrentUser,
    modules::{notifications::service as notification_service, periods::service as period_service},
};

const VALID_PROJECT_ROLES: [&str; 3] = ["manager", "member", "viewer"];

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("项目不存在")]
    NotFound,
    #[error("没有项目管理权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("当前操作不允许：{0}")]
    Conflict(String),
    /// 乐观锁：请求基于旧版本，或未携带版本条件（docs/21 D5）。
    #[error("{0}")]
    VersionConflict(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("数据序列化错误：{0}")]
    Serialization(#[from] serde_json::Error),
}

/// 把乐观锁失败映射成项目错误（docs/21 第 4 层）。
fn map_lock_error(error: optimistic_lock::LockError) -> ProjectError {
    match error {
        optimistic_lock::LockError::NotFound => ProjectError::NotFound,
        optimistic_lock::LockError::Missing => ProjectError::VersionConflict("缺少版本条件：请先读取最新数据，把 updated_at 原样作为 expected_updated_at 传回".to_owned()),
        optimistic_lock::LockError::Conflict => ProjectError::VersionConflict("数据已被他人修改，请重新读取后重试".to_owned()),
        optimistic_lock::LockError::Database(error) => ProjectError::Database(error),
    }
}

#[derive(Debug, Deserialize)]
pub struct ListProjectsQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    /// 过滤归档状态："active" 只活跃 / "archived" 只归档 / "all" 全部。默认 active。
    pub archived: Option<String>,
    /// 回收站「项目」tab:true 时只列已逻辑删除的项目(此时归档过滤无意义 —— 删除就是终态)。
    pub deleted: Option<bool>,
}

impl ListProjectsQuery {
    /// 返回 (page, page_size, archived_filter, deleted_only)
    /// archived_filter = None → 不过滤（全部）；Some(false) → 只活跃；Some(true) → 只归档
    /// 默认 Some(false)（只返回活跃项目，用户最常用的视图）；显式传 "all" 才不过滤
    fn normalized(&self) -> (u64, u64, Option<bool>, bool) {
        let archived_filter = match self.archived.as_deref() {
            Some("archived") => Some(true),
            Some("all") => None, // 显式请求全部才不过滤
            _ => Some(false),    // 默认 + "active" → 只活跃
        };
        (self.page.unwrap_or(1).max(1), self.page_size.unwrap_or(30).clamp(1, 100), archived_filter, self.deleted == Some(true))
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateProjectRequest {
    pub project_key: String,
    pub name: String,
    pub description: Option<String>,
    pub primary_department_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub primary_department_id: Option<Option<Uuid>>,
    /// 乐观锁：请求方读到的 `updated_at`，原样回传（docs/21 D4）。
    #[serde(default)]
    pub expected_updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteProjectRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AddMemberRequest {
    pub user_id: Uuid,
    pub role: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateMemberRequest {
    pub role: String,
}

#[derive(Debug, Serialize)]
pub struct ProjectView {
    pub id: Uuid,
    pub project_key: String,
    pub name: String,
    pub description: Option<String>,
    pub primary_department_id: Option<Uuid>,
    pub archived_at: Option<DateTime<Utc>>,
    /// 回收站「项目」tab 需要删除信息;未删除的项目这两个字段为 null。
    pub deleted_at: Option<DateTime<Utc>>,
    pub delete_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub task_number_seed: i64,
    /// 项目当前(开启中)周期摘要,无开启周期为 null;list/detail 才回填。
    pub current_period: Option<period_service::PeriodBrief>,
    /// 项目绑定的代码仓库地址(未绑定为 null);list/detail 才回填。
    /// 与独立端点 `/projects/{key}/repo` 同值 —— 那条路留给设置页单独读写,
    /// 这里并进主数据让 list/detail 一次拿到(MCP 的 list_projects/get_project 靠它)。
    pub repo_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProjectListResponse {
    pub items: Vec<ProjectView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}

#[derive(Debug, Serialize)]
pub struct ProjectMemberView {
    pub user_id: Uuid,
    pub account: String,
    pub display_name: String,
    pub role: String,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    /// 账号是否在职(is_active)。停用的账号仍是项目成员(历史数据要展示),
    /// 但**不应出现在负责人/评审人等候选下拉里** —— 前端 `activeMembers` 统一过滤。
    pub is_active: bool,
    /// 成员来源:direct=显式添加,department=部门授权(沿层级向下展开)。
    pub source: String,
    /// 部门来源成员的所在部门,直接成员为 null。
    pub department_id: Option<Uuid>,
    pub department_name: Option<String>,
    /// 该用户经部门授权得到的**最强**角色(仅 direct 行可能非空)。
    /// 生效角色 = max(role, dept_role)(strongest 模型,只能升权)——
    /// 个人卡 viewer + 部门卡 member 时生效为 member,前端必须把这笔账显示出来,
    /// 否则管理员会误以为「设了观察者」而对方实际一直是成员。
    pub dept_role: Option<String>,
    /// 提供 dept_role 的所在部门名(与 department_name 同口径:用户自己的部门)。
    pub dept_department_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProjectMembersResponse {
    pub items: Vec<ProjectMemberView>,
}

#[derive(Debug, Serialize)]
pub struct ProjectDepartmentGrantView {
    pub department_id: Uuid,
    pub role: String,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct ProjectDepartmentGrantsResponse {
    pub items: Vec<ProjectDepartmentGrantView>,
}

/// 项目绑定的代码仓库（外挂式关联的第一步，只存「代码在哪」）。
/// 没有绑定时 `remote_url` 为 null —— 前端据此显示空态，不编造默认值。
#[derive(Debug, Serialize)]
pub struct ProjectRepoView {
    pub remote_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SetProjectRepoRequest {
    pub remote_url: String,
}

/// git remote 既有 https/ssh 也有 `git@host:owner/repo.git` 这种 scp 写法，不做 URL 解析，
/// 只挡空串和超长（防止把整段文本塞进这一列）。真值在用户自己的仓库里，这里只是展示元数据。
const REMOTE_URL_MAX: usize = 2048;

#[derive(Debug, FromQueryResult)]
struct MemberRow {
    user_id: Uuid,
    account: String,
    display_name: String,
    is_active: bool,
    role: String,
    created_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    source: String,
    department_id: Option<Uuid>,
    department_name: Option<String>,
    dept_role: Option<String>,
    dept_department_name: Option<String>,
}

#[derive(Debug, FromQueryResult)]
struct DepartmentGrantRow {
    department_id: Uuid,
    role: String,
    created_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, query: &ListProjectsQuery) -> Result<ProjectListResponse, ProjectError> {
    let (page, page_size, archived_filter, deleted_only) = query.normalized();
    let mut count_stmt = projects::Entity::find();
    let mut list_stmt = projects::Entity::find()
        .order_by_desc(projects::Column::UpdatedAt)
        .order_by_desc(projects::Column::Id)
        .offset((page - 1) * page_size)
        .limit(page_size + 1);

    if deleted_only {
        // 回收站「项目」tab:只列已逻辑删除的项目;归档过滤此时无意义(删除就是终态),跳过
        count_stmt = count_stmt.filter(projects::Column::DeletedAt.is_not_null());
        list_stmt = list_stmt.filter(projects::Column::DeletedAt.is_not_null());
    } else {
        count_stmt = count_stmt.filter(projects::Column::DeletedAt.is_null());
        list_stmt = list_stmt.filter(projects::Column::DeletedAt.is_null());
        // 归档状态过滤
        match archived_filter {
            Some(false) => {
                count_stmt = count_stmt.filter(projects::Column::ArchivedAt.is_null());
                list_stmt = list_stmt.filter(projects::Column::ArchivedAt.is_null());
            }
            Some(true) => {
                count_stmt = count_stmt.filter(projects::Column::ArchivedAt.is_not_null());
                list_stmt = list_stmt.filter(projects::Column::ArchivedAt.is_not_null());
            }
            None => { /*不过滤，active + archived 都返回 */ }
        }
    }

    if !current_user.system_role.is_super_admin() {
        // 回收站「项目」tab 不能复用 visible_project_ids —— 那个集合刻意排除软删项目，
        // 会让项目负责人看不到自己删掉的项目（也就没法恢复，尽管 restore 接口允许）。
        let ids = if deleted_only {
            authz::deleted_manager_project_ids(db, current_user.user_id).await?
        } else {
            authz::visible_project_ids(db, current_user.user_id).await?
        };
        if ids.is_empty() {
            return Ok(ProjectListResponse {
                items: vec![],
                page,
                page_size,
                has_more: false,
                total: 0,
            });
        }
        count_stmt = count_stmt.filter(projects::Column::Id.is_in(ids.clone()));
        list_stmt = list_stmt.filter(projects::Column::Id.is_in(ids));
    }

    let total = count_stmt.count(db).await?;
    let mut models = list_stmt.all(db).await?;
    let has_more = models.len() > page_size as usize;
    models.truncate(page_size as usize);
    let project_ids: Vec<Uuid> = models.iter().map(|model| model.id).collect();
    let briefs = period_service::current_period_briefs(db, &project_ids).await.map_err(map_period_error)?;
    let repos = repo_urls_by_project(db, &project_ids).await?;
    Ok(ProjectListResponse {
        items: models
            .into_iter()
            .map(|model| {
                let current_period = briefs.get(&model.id).cloned();
                let repo_url = repos.get(&model.id).cloned();
                let mut view: ProjectView = model.into();
                view.current_period = current_period;
                view.repo_url = repo_url;
                view
            })
            .collect(),
        page,
        page_size,
        has_more,
        total,
    })
}

/// 批量取项目仓库地址(project_id → remote_url),给 list 回填用,避免逐项目查(N+1)。
async fn repo_urls_by_project(db: &DatabaseConnection, project_ids: &[Uuid]) -> Result<HashMap<Uuid, String>, ProjectError> {
    if project_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = project_repos::Entity::find()
        .filter(project_repos::Column::ProjectId.is_in(project_ids.to_vec()))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|r| (r.project_id, r.remote_url)).collect())
}

/// 周期摘要查询只会出数据库错误,其余按数据库错误透传。
fn map_period_error(error: period_service::PeriodError) -> ProjectError {
    match error {
        period_service::PeriodError::Database(e) => ProjectError::Database(e),
        other => ProjectError::Database(sea_orm::DbErr::Custom(other.to_string())),
    }
}

/// 建项目时把「主责部门」落成一条**真实的部门授权**（`role = member`）。
///
/// ⚠️ 这一步不是可有可无的：`projects.primary_department_id` 本身**不产生任何权限**
/// —— 它只在审计里被翻译成「主责部门」显示、以及另存为模板时被带过去。
/// 不建这条授权，就会出现「建项目时选了主责部门，那个部门的人却看不到项目」这种反直觉结果。
/// 授权沿 `department_closure` **向下展开**，所以授权上级部门 = 自动包含它所有下级部门。
///
/// ⚠️ 只在**建项目**时播种一次。之后调整谁能进这个项目，一律去「项目 → 成员」页；
/// `update` 改 `primary_department_id` **不会**自动增删授权 —— **不自动收回是故意的**：
/// 悄悄收回权限比悄悄多给权限更难排查。
pub(crate) async fn seed_primary_department_grant(txn: &impl ConnectionTrait, project_id: Uuid, department_id: Option<Uuid>, now: DateTime<Utc>) -> Result<(), sea_orm::DbErr> {
    let Some(department_id) = department_id else {
        return Ok(());
    };
    project_department_grants::ActiveModel {
        project_id: Set(project_id),
        department_id: Set(department_id),
        role: Set("member".to_owned()),
        created_at: Set(now),
        revoked_at: Set(None),
    }
    .insert(txn)
    .await?;
    Ok(())
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, request: CreateProjectRequest) -> Result<ProjectView, ProjectError> {
    let project_key = normalize_project_key(request.project_key)?;
    let name = required_name(request.name)?;
    if let Some(department_id) = request.primary_department_id {
        ensure_department(db, department_id).await?;
    }
    // key 占用预检查:软删项目仍占着 key(全量唯一索引,恢复原样带回),直接报「已存在」会让用户找不到占用源。
    // 并发竞争仍由 insert 的唯一约束 + map_unique_project_key 兜底。
    if let Ok(existing) = find_project_any(db, &project_key).await {
        if existing.deleted_at.is_some() {
            // 只有能恢复的人（项目负责人/超管）才引导去回收站；永久删除仅超管可做，
            // 对其他人提「永久删除后再用」等于让他做一件做不到的事。
            let can_restore = authz::effective_project_role(db, current_user.system_role, current_user.user_id, existing.id)
                .await?
                .can_manage_project();
            let message = if can_restore {
                format!("项目 Key「{}」被回收站里的项目占用，恢复它或换个 Key", project_key)
            } else {
                format!("项目 Key「{}」被回收站里的项目占用，请换个 Key", project_key)
            };
            return Err(ProjectError::Conflict(message));
        }
        return Err(ProjectError::Conflict("项目 Key 已存在".to_owned()));
    }
    let now = Utc::now();
    let txn = db.begin().await?;
    let project = projects::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_key: Set(project_key),
        name: Set(name),
        description: Set(request.description),
        primary_department_id: Set(request.primary_department_id),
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
    .map_err(map_unique_project_key)?;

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

    project_members::ActiveModel {
        project_id: Set(project.id),
        user_id: Set(current_user.user_id),
        role: Set("manager".to_owned()),
        created_at: Set(now),
        revoked_at: Set(None),
    }
    .insert(&txn)
    .await?;

    // 「主责部门」落成一条真实的部门授权 —— 见 helper 的注释
    seed_primary_department_grant(&txn, project.id, request.primary_department_id, now).await?;

    // 默认流转规则 (基线 5 条与 migration 回填保持一致；交接单两条见下方说明)
    // 交接单只卡「交付型」任务：功能/设计有交付物可验收，缺陷/回退/优化/重构/文档/维护
    // 进出评审中不该被强制填单（见 m20261016_000084 的设计说明与 docs/22 §7）。
    // 历史默认 task_types=None（全部类型）过重，且与「研发标准流程」模板只卡 feature 相矛盾；
    // 这里只改**新建项目**的默认值，存量项目保持原配置不动。
    let default_handover_task_types = Some(vec!["feature".to_owned(), "design".to_owned()]);
    let default_transition_rules: Vec<project_transition_rules::ActiveModel> = vec![
        // 100: manager -> allow (一切)
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(None),
            to_category: Set(None),
            project_role: Set(Some("manager".to_owned())),
            task_relation: Set(None),
            action: Set("allow".to_owned()),
            priority: Set(100),
            task_types: Set(None),
            created_at: Set(now),
        },
        // 90: reviewer -> allow (一切)
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(None),
            to_category: Set(None),
            project_role: Set(None),
            task_relation: Set(Some("reviewer".to_owned())),
            action: Set("allow".to_owned()),
            priority: Set(90),
            task_types: Set(None),
            created_at: Set(now),
        },
        // 85: assignee + to_category='done' -> block
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(None),
            to_category: Set(Some("done".to_owned())),
            project_role: Set(None),
            task_relation: Set(Some("assignee".to_owned())),
            action: Set("block".to_owned()),
            priority: Set(85),
            task_types: Set(None),
            created_at: Set(now),
        },
        // 80: assignee -> allow (非 done, 上面 block 优先级更高所以 done 被挡)
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(None),
            to_category: Set(None),
            project_role: Set(None),
            task_relation: Set(Some("assignee".to_owned())),
            action: Set("allow".to_owned()),
            priority: Set(80),
            task_types: Set(None),
            created_at: Set(now),
        },
        // 0: * -> block (兜底)
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(None),
            to_category: Set(None),
            project_role: Set(None),
            task_relation: Set(None),
            action: Set("block".to_owned()),
            priority: Set(0),
            task_types: Set(None),
            created_at: Set(now),
        },
        // require_handover 两条（进/出「评审中」）——存在性开关，不参与 allow/block 优先级竞争。
        // 默认开（沿用硬编码时代行为），但适用类型收窄到交付型任务，不再全类型强制填单。
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(None),
            to_category: Set(Some("review".to_owned())),
            project_role: Set(None),
            task_relation: Set(None),
            action: Set("require_handover".to_owned()),
            priority: Set(0),
            task_types: Set(default_handover_task_types.clone()),
            created_at: Set(now),
        },
        project_transition_rules::ActiveModel {
            id: Set(Uuid::now_v7()),
            project_id: Set(project.id),
            from_category: Set(Some("review".to_owned())),
            to_category: Set(None),
            project_role: Set(None),
            task_relation: Set(None),
            action: Set("require_handover".to_owned()),
            priority: Set(0),
            task_types: Set(default_handover_task_types),
            created_at: Set(now),
        },
    ];
    project_transition_rules::Entity::insert_many(default_transition_rules).exec(&txn).await?;

    write_project_log(
        &txn,
        current_user,
        &project,
        "create",
        format!("创建项目 {}", project.project_key),
        json!({ "project_key": project.project_key, "manager_user_id": current_user.user_id, "primary_department_id": request.primary_department_id }),
        Some(serde_json::to_value(&project)?),
        serde_json::to_value(&project).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(project.into())
}

pub async fn detail(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<ProjectView, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_visible(db, current_user, project.id).await?;
    let briefs = period_service::current_period_briefs(db, &[project.id]).await.map_err(map_period_error)?;
    let repos = repo_urls_by_project(db, &[project.id]).await?;
    let mut view: ProjectView = project.into();
    view.current_period = briefs.get(&view.id).cloned();
    view.repo_url = repos.get(&view.id).cloned();
    Ok(view)
}

pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: UpdateProjectRequest) -> Result<ProjectView, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    if let Some(primary_department_id) = request.primary_department_id.flatten() {
        ensure_department(db, primary_department_id).await?;
    }
    let old = serde_json::to_value(&project)?;
    let mut active: projects::ActiveModel = project.clone().into();
    let mut diff = serde_json::Map::new();
    if let Some(name) = request.name {
        let name = required_name(name)?;
        active.name = Set(name.clone());
        diff.insert("name".to_owned(), json!(name));
    }
    if let Some(description) = request.description {
        let description = description.trim().to_owned();
        active.description = Set((!description.is_empty()).then_some(description.clone()));
        diff.insert("description".to_owned(), json!(description));
    }
    if let Some(primary_department_id) = request.primary_department_id {
        active.primary_department_id = Set(primary_department_id);
        diff.insert("primary_department_id".to_owned(), json!(primary_department_id));
    }
    if diff.is_empty() {
        return Ok(project.into());
    }
    let now = Utc::now();
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    // 乐观锁：请求基于旧版本时拒绝覆盖（docs/21 第 4 层）。
    optimistic_lock::lock_and_check(&txn, projects::Entity::find_by_id(project.id), request.expected_updated_at)
        .await
        .map_err(map_lock_error)?;
    let updated = active.update(&txn).await?;
    write_project_log(
        &txn,
        current_user,
        &updated,
        "update",
        format!("更新项目 {}", updated.project_key),
        serde_json::Value::Object(diff),
        Some(old),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(updated.into())
}

pub async fn archive(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<ProjectView, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    if project.archived_at.is_some() {
        return Ok(project.into());
    }
    let old = serde_json::to_value(&project)?;
    let now = Utc::now();
    let mut active: projects::ActiveModel = project.into();
    active.archived_at = Set(Some(now));
    active.archived_by = Set(Some(current_user.user_id));
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    let archived = active.update(&txn).await?;
    write_project_log(
        &txn,
        current_user,
        &archived,
        "archive",
        format!("归档项目 {}", archived.project_key),
        json!({ "archived_at": now, "archived_by": current_user.user_id }),
        Some(old),
        serde_json::to_value(&archived).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(archived.into())
}

pub async fn restore(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<ProjectView, ProjectError> {
    let project = find_project_any(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    if project.archived_at.is_none() && project.deleted_at.is_none() {
        return Ok(project.into());
    }
    let old = serde_json::to_value(&project)?;
    let now = Utc::now();
    let mut active: projects::ActiveModel = project.into();
    active.archived_at = Set(None);
    active.archived_by = Set(None);
    active.deleted_at = Set(None);
    active.deleted_by = Set(None);
    active.delete_reason = Set(None);
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    let restored = active.update(&txn).await?;
    write_project_log(
        &txn,
        current_user,
        &restored,
        "restore",
        format!("恢复项目 {}", restored.project_key),
        json!({ "restored": true }),
        Some(old),
        serde_json::to_value(&restored).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(restored.into())
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: DeleteProjectRequest) -> Result<(), ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let now = Utc::now();
    let old = serde_json::to_value(&project)?;
    let mut active: projects::ActiveModel = project.into();
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.delete_reason = Set(request.reason.clone());
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    let deleted = active.update(&txn).await?;
    // 项目被删 ⇒ 挂在它上面的待审批单立即作废。不做的话它们会一直停在审批队列里，
    // 而批准重放必然因项目不存在失败（用户 2026-10-25 报的「删了项目审批单还在」）。
    crate::modules::tasks::pending_change::cancel_for_project(&txn, deleted.id, Some(current_user.user_id), "项目已删除，审批单作废", now).await?;
    write_project_log(
        &txn,
        current_user,
        &deleted,
        "logical_delete",
        format!("删除项目 {}", deleted.project_key),
        json!({ "deleted_at": now, "deleted_by": current_user.user_id, "reason": request.reason }),
        Some(old),
        serde_json::to_value(&deleted).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

// ---------- 彻底删除(回收站终点) ----------

#[derive(Debug, Deserialize)]
pub struct PurgeQuery {
    /// 默认 true:只演习不删。真删必须显式传 `dry_run=false`,与存储 GC 的演习传统一致。
    pub dry_run: Option<bool>,
}

/// purge 清单里一张表的行数。`cascade=true` 表示该行数由父表 DELETE CASCADE 连带,
/// 只统计不执行(统计必须排在父表删除之前)。
#[derive(Debug, Clone, Serialize)]
pub struct PurgeTableCount {
    pub table: String,
    pub count: u64,
    pub cascade: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PurgeManifest {
    pub project_id: Uuid,
    pub project_key: String,
    pub project_name: String,
    pub dry_run: bool,
    pub tables: Vec<PurgeTableCount>,
    pub total_rows: u64,
}

/// 彻底删除:物理删除回收站里的项目及其全部业务数据,**不可逆**。
///
/// - 仅超管;项目必须先逻辑删除(恢复走 `restore`)。
/// - `dry_run=true` 只统计不删,步骤定义与真删完全同源,演习结果可信。
/// - `operation_logs` / `email_deliveries` 保留(审计与外发历史);purge 动作本身写一条审计日志。
/// - `storage_files` 不直接删:`wiki_file_refs` / `task_attachments` / `wiki_crdt` / `wiki_versions`
///   清零后,文件由存储 GC 周期任务判定无引用并物理回收。
pub async fn purge(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, dry_run: bool) -> Result<PurgeManifest, ProjectError> {
    if !current_user.system_role.is_super_admin() {
        return Err(ProjectError::Forbidden);
    }
    let project = find_project_any(db, project_key).await?;
    if project.deleted_at.is_none() {
        return Err(ProjectError::Conflict("只能彻底删除回收站里的项目(请先逻辑删除)".to_owned()));
    }
    let pid = project.id;
    // 四个 id 集:任务 / 项目文档 / 项目目录 / 分片上传会话。物理删除不筛 deleted_at,软删行一并带走。
    let task_ids = collect_ids(db, "SELECT id FROM tasks WHERE project_id = $1", vec![pid.into()]).await?;
    let wiki_ids = collect_ids(db, "SELECT id FROM wikis WHERE scope = 'project' AND scope_id = $1", vec![pid.into()]).await?;
    let folder_ids = collect_ids(db, "SELECT id FROM wiki_folders WHERE scope = 'project' AND scope_id = $1", vec![pid.into()]).await?;
    let session_ids = collect_ids(db, "SELECT id FROM attachment_upload_sessions WHERE task_id = ANY($1)", vec![task_ids.clone().into()]).await?;
    // wiki_references.target_id 是多态目标(文档或任务),两侧都要清
    let mut target_ids = wiki_ids.clone();
    target_ids.extend_from_slice(&task_ids);

    // 步骤表:(表名, FROM 起的 SQL 片段, 参数, 是否级联统计)。顺序即删除顺序:
    // pending_changes 对 projects/tasks 是 NO ACTION 外键,必须最先;
    // 级联统计必须排在其父表删除之前(真删时父表 DELETE 会连带清掉它们)。
    let steps: Vec<(&str, &str, Vec<Value>, bool)> = vec![
        ("pending_changes", "pending_changes WHERE project_id = $1", vec![pid.into()], false),
        ("attachment_upload_chunks", "attachment_upload_chunks WHERE session_id = ANY($1)", vec![session_ids.into()], false),
        ("attachment_upload_sessions", "attachment_upload_sessions WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        (
            "task_dependencies",
            "task_dependencies WHERE task_id = ANY($1) OR depends_on_task_id = ANY($1)",
            vec![task_ids.clone().into()],
            false,
        ),
        ("custom_field_values", "custom_field_values WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_labels", "task_labels WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_periods", "task_periods WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_attachments", "task_attachments WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("task_comments", "task_comments WHERE task_id = ANY($1)", vec![task_ids.clone().into()], false),
        ("work_logs", "work_logs WHERE project_id = $1", vec![pid.into()], false),
        (
            "wiki_references",
            "wiki_references WHERE source_wiki_id = ANY($1) OR target_id = ANY($2)",
            vec![wiki_ids.clone().into(), target_ids.into()],
            false,
        ),
        (
            "notifications",
            "notifications WHERE wiki_id = ANY($1) OR project_key = $2",
            vec![wiki_ids.clone().into(), project.project_key.clone().into()],
            false,
        ),
        ("alert_rule_ignores", "alert_rule_ignores WHERE project_id = $1", vec![pid.into()], false),
        (
            "task_handovers",
            "task_handovers WHERE task_id = ANY($1) OR wiki_id = ANY($2)",
            vec![task_ids.clone().into(), wiki_ids.clone().into()],
            true,
        ),
        (
            "task_wiki_links",
            "task_wiki_links WHERE task_id = ANY($1) OR wiki_id = ANY($2)",
            vec![task_ids.clone().into(), wiki_ids.clone().into()],
            true,
        ),
        ("wiki_crdt", "wiki_crdt WHERE wiki_id = ANY($1)", vec![wiki_ids.clone().into()], true),
        ("wiki_versions", "wiki_versions WHERE wiki_id = ANY($1)", vec![wiki_ids.clone().into()], true),
        ("wiki_grants", "wiki_grants WHERE wiki_id = ANY($1)", vec![wiki_ids.clone().into()], true),
        ("wiki_file_refs", "wiki_file_refs WHERE wiki_id = ANY($1)", vec![wiki_ids.clone().into()], true),
        ("wiki_folder_grants", "wiki_folder_grants WHERE folder_id = ANY($1)", vec![folder_ids.clone().into()], true),
        ("project_transition_rules", "project_transition_rules WHERE project_id = $1", vec![pid.into()], true),
        ("project_repos", "project_repos WHERE project_id = $1", vec![pid.into()], true),
        ("tasks", "tasks WHERE project_id = $1", vec![pid.into()], false),
        ("wikis", "wikis WHERE id = ANY($1)", vec![wiki_ids.into()], false),
        ("wiki_folders", "wiki_folders WHERE id = ANY($1)", vec![folder_ids.into()], false),
        ("project_members", "project_members WHERE project_id = $1", vec![pid.into()], false),
        ("project_department_grants", "project_department_grants WHERE project_id = $1", vec![pid.into()], false),
        ("project_statuses", "project_statuses WHERE project_id = $1", vec![pid.into()], false),
        ("milestones", "milestones WHERE project_id = $1", vec![pid.into()], false),
        ("periods", "periods WHERE project_id = $1", vec![pid.into()], false),
        ("labels", "labels WHERE project_id = $1", vec![pid.into()], false),
        ("custom_field_definitions", "custom_field_definitions WHERE project_id = $1", vec![pid.into()], false),
        ("projects", "projects WHERE id = $1", vec![pid.into()], false),
    ];

    let mut tables: Vec<PurgeTableCount> = Vec::with_capacity(steps.len());
    if dry_run {
        for (table, from_where, values, cascade) in &steps {
            tables.push(PurgeTableCount {
                table: (*table).to_owned(),
                count: count_step(db, from_where, values.clone()).await?,
                cascade: *cascade,
            });
        }
    } else {
        let old = serde_json::to_value(&project)?;
        let txn = db.begin().await?;
        for (table, from_where, values, cascade) in &steps {
            let count = if *cascade {
                count_step(&txn, from_where, values.clone()).await?
            } else {
                delete_step(&txn, from_where, values.clone()).await?
            };
            tables.push(PurgeTableCount {
                table: (*table).to_owned(),
                count,
                cascade: *cascade,
            });
        }
        write_project_log(
            &txn,
            current_user,
            &project,
            "purge",
            format!("彻底删除项目 {}({})", project.project_key, project.name),
            json!({ "dry_run": false, "tables": serde_json::to_value(&tables)? }),
            Some(old),
            None,
        )
        .await?;
        txn.commit().await?;
    }
    let total_rows = tables.iter().map(|t| t.count).sum();
    Ok(PurgeManifest {
        project_id: pid,
        project_key: project.project_key.clone(),
        project_name: project.name.clone(),
        dry_run,
        tables,
        total_rows,
    })
}

async fn collect_ids(db: &DatabaseConnection, sql: &str, values: Vec<Value>) -> Result<Vec<Uuid>, ProjectError> {
    let rows = db.query_all_raw(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)).await?;
    Ok(rows.into_iter().filter_map(|row| row.try_get::<Uuid>("", "id").ok()).collect())
}

async fn count_step<C: ConnectionTrait + Send + Sync>(conn: &C, from_where: &str, values: Vec<Value>) -> Result<u64, ProjectError> {
    let row = conn
        .query_one_raw(Statement::from_sql_and_values(DatabaseBackend::Postgres, format!("SELECT count(*) AS c FROM {from_where}"), values))
        .await?
        .ok_or_else(|| ProjectError::InvalidInput("purge 计数查询异常".to_owned()))?;
    Ok(row.try_get::<i64>("", "c").unwrap_or(0) as u64)
}

async fn delete_step<C: ConnectionTrait + Send + Sync>(conn: &C, from_where: &str, values: Vec<Value>) -> Result<u64, ProjectError> {
    Ok(conn
        .execute_raw(Statement::from_sql_and_values(DatabaseBackend::Postgres, format!("DELETE FROM {from_where}"), values))
        .await?
        .rows_affected())
}

pub async fn list_members(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<ProjectMembersResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_visible(db, current_user, project.id).await?;
    // 显式成员 ∪ 部门授权展开的成员(沿 department_closure 向下)。同时是显式成员的人按显式记录展示;
    // 已被撤销显式成员但部门授权仍生效的人,以部门来源继续列出,与鉴权口径一致。
    let rows = MemberRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        // direct 行额外 LEFT JOIN 一次 dept:把「同一个人还有部门卡」这个信息带出来
        // (dept_role/dept_department_name)。此前直接成员只显示个人卡角色,部门卡被静默
        // 盖住 —— strongest 模型下生效角色可能高于显示值,管理员会被误导(监理事件)。
        "WITH direct AS (SELECT pm.user_id, u.account, u.display_name, u.is_active, pm.role, pm.created_at, pm.revoked_at FROM project_members pm JOIN users u ON u.id = pm.user_id WHERE pm.project_id = $1), dept AS (SELECT DISTINCT ON (ud.user_id) ud.user_id, u.account, u.display_name, u.is_active, pdg.role, pdg.created_at, ud.department_id, dep.name AS department_name FROM project_department_grants pdg JOIN department_closure dc ON dc.ancestor_id = pdg.department_id JOIN user_departments ud ON ud.department_id = dc.descendant_id JOIN users u ON u.id = ud.user_id JOIN departments dep ON dep.id = ud.department_id WHERE pdg.project_id = $1 AND pdg.revoked_at IS NULL AND ud.revoked_at IS NULL AND u.deleted_at IS NULL ORDER BY ud.user_id, CASE pdg.role WHEN 'member' THEN 2 WHEN 'viewer' THEN 1 ELSE 0 END DESC, dep.name ASC) SELECT d.user_id, d.account, d.display_name, d.is_active, d.role, d.created_at, d.revoked_at, 'direct'::text AS source, NULL::uuid AS department_id, NULL::text AS department_name, dept.role AS dept_role, dept.department_name AS dept_department_name FROM direct d LEFT JOIN dept ON dept.user_id = d.user_id UNION ALL SELECT user_id, account, display_name, is_active, role, created_at, NULL::timestamptz AS revoked_at, 'department'::text AS source, department_id, department_name, NULL::text AS dept_role, NULL::text AS dept_department_name FROM dept WHERE user_id NOT IN (SELECT user_id FROM direct WHERE revoked_at IS NULL) ORDER BY revoked_at NULLS FIRST, created_at ASC, user_id ASC",
        [project.id.into()],
    ))
    .all(db)
    .await?;
    Ok(ProjectMembersResponse {
        items: rows
            .into_iter()
            .map(|row| ProjectMemberView {
                user_id: row.user_id,
                account: row.account,
                display_name: row.display_name,
                role: row.role,
                created_at: row.created_at,
                revoked_at: row.revoked_at,
                is_active: row.is_active,
                source: row.source,
                department_id: row.department_id,
                department_name: row.department_name,
                dept_role: row.dept_role,
                dept_department_name: row.dept_department_name,
            })
            .collect(),
    })
}

pub async fn add_member(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: AddMemberRequest) -> Result<ProjectMembersResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let role = normalize_role(request.role)?;
    let user = users::Entity::find_by_id(request.user_id)
        .filter(users::Column::DeletedAt.is_null())
        .filter(users::Column::IsActive.eq(true))
        .one(db)
        .await?
        .ok_or_else(|| ProjectError::InvalidInput("目标用户不存在或已停用".to_owned()))?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let existing = project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project.id))
        .filter(project_members::Column::UserId.eq(request.user_id))
        .one(&txn)
        .await?;
    // 只有「新成员」或「被撤销后重新加回」才发通知；已在项目里只改角色不打扰。
    let mut newly_added = true;
    if let Some(existing) = existing {
        newly_added = existing.revoked_at.is_some();
        let mut active: project_members::ActiveModel = existing.into();
        active.role = Set(role.clone());
        active.revoked_at = Set(None);
        active.update(&txn).await?;
    } else {
        project_members::ActiveModel {
            project_id: Set(project.id),
            user_id: Set(request.user_id),
            role: Set(role.clone()),
            created_at: Set(now),
            revoked_at: Set(None),
        }
        .insert(&txn)
        .await?;
    }
    write_project_log(
        &txn,
        current_user,
        &project,
        "member_add",
        format!("添加项目成员 {}", user.account),
        json!({ "user_id": request.user_id, "role": role }),
        None,
        None,
    )
    .await?;
    // 被加进项目是「和自己直接相关」的事 ⇒ 通知本人（2026-10-11 补；此前 projects 模块零通知）。
    // 深链靠 `project_key`（无任务上下文），走 `notify_project_event`（站内 + 邮件）。
    if newly_added {
        let actor_name = notification_service::display_name_of(db, current_user.user_id).await.unwrap_or_else(|_| "管理员".to_owned());
        let summary = format!("{actor_name} 把你加入了项目「{}」", project.name);
        notification_service::notify_project_event(
            &txn,
            &[request.user_id],
            current_user.user_id,
            &actor_name,
            &project.project_key,
            notification_service::KIND_PROJECT_ADDED,
            summary,
        )
        .await?;
    }
    txn.commit().await?;
    list_members(db, current_user, project_key).await
}

#[derive(Debug, Deserialize)]
pub struct MemberCandidatesQuery {
    pub search: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MemberCandidateView {
    pub user_id: Uuid,
    pub account: String,
    pub display_name: String,
    /// 已是显式成员
    pub in_project: bool,
    /// 由部门授权带入(含层级展开)
    pub via_department: bool,
    /// 所属部门名列表,用于区分同名用户
    pub departments: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct MemberCandidatesResponse {
    pub items: Vec<MemberCandidateView>,
}

#[derive(Debug, FromQueryResult)]
struct MemberCandidateRow {
    user_id: Uuid,
    account: String,
    display_name: String,
    in_project: bool,
    via_department: bool,
}

// 添加成员时按姓名/账号模糊搜索候选;同名用户靠账号与部门区分,
// in_project/via_department 标记已在名单中的人,避免重复添加造成困惑。
pub async fn list_member_candidates(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, query: &MemberCandidatesQuery) -> Result<MemberCandidatesResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let search = query.search.as_deref().map(str::trim).filter(|search| !search.is_empty());
    let pattern = match search {
        Some(search) => format!("%{search}%"),
        None => return Ok(MemberCandidatesResponse { items: vec![] }),
    };
    let rows = MemberCandidateRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT u.id AS user_id, u.account, u.display_name, \
         EXISTS(SELECT 1 FROM project_members pm WHERE pm.project_id = $2 AND pm.user_id = u.id AND pm.revoked_at IS NULL) AS in_project, \
         EXISTS(SELECT 1 FROM project_department_grants pdg JOIN department_closure dc ON dc.ancestor_id = pdg.department_id JOIN user_departments ud ON ud.department_id = dc.descendant_id AND ud.revoked_at IS NULL WHERE pdg.project_id = $2 AND pdg.revoked_at IS NULL AND ud.user_id = u.id) AS via_department \
         FROM users u WHERE u.deleted_at IS NULL AND u.is_active AND (u.display_name ILIKE $1 OR u.account ILIKE $1) \
         ORDER BY u.display_name ASC, u.account ASC LIMIT 20",
        [pattern.into(), project.id.into()],
    ))
    .all(db)
    .await?;
    let user_ids: Vec<Uuid> = rows.iter().map(|row| row.user_id).collect();
    let mut department_map: HashMap<Uuid, Vec<String>> = HashMap::new();
    if !user_ids.is_empty() {
        let memberships = user_departments::Entity::find()
            .filter(user_departments::Column::UserId.is_in(user_ids))
            .filter(user_departments::Column::RevokedAt.is_null())
            .all(db)
            .await?;
        let dept_ids: Vec<Uuid> = memberships.iter().map(|membership| membership.department_id).collect();
        let name_map: HashMap<Uuid, String> = if dept_ids.is_empty() {
            HashMap::new()
        } else {
            departments::Entity::find()
                .filter(departments::Column::Id.is_in(dept_ids))
                .filter(departments::Column::DeletedAt.is_null())
                .all(db)
                .await?
                .into_iter()
                .map(|department| (department.id, department.name))
                .collect()
        };
        for membership in memberships {
            if let Some(name) = name_map.get(&membership.department_id) {
                department_map.entry(membership.user_id).or_default().push(name.clone());
            }
        }
    }
    Ok(MemberCandidatesResponse {
        items: rows
            .into_iter()
            .map(|row| MemberCandidateView {
                user_id: row.user_id,
                account: row.account,
                display_name: row.display_name,
                in_project: row.in_project,
                via_department: row.via_department,
                departments: {
                    let mut names = department_map.remove(&row.user_id).unwrap_or_default();
                    names.sort();
                    names
                },
            })
            .collect(),
    })
}

pub async fn update_member(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, user_id: Uuid, request: UpdateMemberRequest) -> Result<ProjectMembersResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let role = normalize_role(request.role)?;
    let member = project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project.id))
        .filter(project_members::Column::UserId.eq(user_id))
        .filter(project_members::Column::RevokedAt.is_null())
        .one(db)
        .await?
        .ok_or(ProjectError::NotFound)?;
    if member.role == "manager" && role != "manager" {
        ensure_another_manager(db, project.id, user_id).await?;
    }
    let old_role = member.role.clone();
    let txn = db.begin().await?;
    let mut active: project_members::ActiveModel = member.into();
    active.role = Set(role.clone());
    active.update(&txn).await?;
    write_project_log(
        &txn,
        current_user,
        &project,
        "member_update",
        format!("变更项目成员角色 {} -> {}", old_role, role),
        json!({ "user_id": user_id, "from_role": old_role, "to_role": role }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    list_members(db, current_user, project_key).await
}

pub async fn revoke_member(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, user_id: Uuid) -> Result<ProjectMembersResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let member = project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project.id))
        .filter(project_members::Column::UserId.eq(user_id))
        .filter(project_members::Column::RevokedAt.is_null())
        .one(db)
        .await?
        .ok_or(ProjectError::NotFound)?;
    if member.role == "manager" {
        ensure_another_manager(db, project.id, user_id).await?;
    }
    let now = Utc::now();
    let txn = db.begin().await?;
    let mut active: project_members::ActiveModel = member.into();
    active.revoked_at = Set(Some(now));
    active.update(&txn).await?;
    write_project_log(
        &txn,
        current_user,
        &project,
        "member_revoke",
        format!("撤销项目成员 {}", user_id),
        json!({ "user_id": user_id, "revoked_at": now }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    list_members(db, current_user, project_key).await
}

pub async fn list_department_grants(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<ProjectDepartmentGrantsResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_visible(db, current_user, project.id).await?;
    let rows = DepartmentGrantRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT department_id, role, created_at, revoked_at FROM project_department_grants WHERE project_id = $1 ORDER BY revoked_at NULLS FIRST, created_at ASC, department_id ASC",
        [project.id.into()],
    ))
    .all(db)
    .await?;
    Ok(ProjectDepartmentGrantsResponse {
        items: rows
            .into_iter()
            .map(|row| ProjectDepartmentGrantView {
                department_id: row.department_id,
                role: row.role,
                created_at: row.created_at,
                revoked_at: row.revoked_at,
            })
            .collect(),
    })
}

pub async fn grant_department(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, department_id: Uuid, role: String) -> Result<ProjectDepartmentGrantsResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let role = normalize_department_role(role)?;
    ensure_department(db, department_id).await?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let existing = project_department_grants::Entity::find()
        .filter(project_department_grants::Column::ProjectId.eq(project.id))
        .filter(project_department_grants::Column::DepartmentId.eq(department_id))
        .one(&txn)
        .await?;
    if let Some(existing) = existing {
        let mut active: project_department_grants::ActiveModel = existing.into();
        active.role = Set(role.clone());
        active.revoked_at = Set(None);
        active.update(&txn).await?;
    } else {
        project_department_grants::ActiveModel {
            project_id: Set(project.id),
            department_id: Set(department_id),
            role: Set(role.clone()),
            created_at: Set(now),
            revoked_at: Set(None),
        }
        .insert(&txn)
        .await?;
    }
    write_project_log(
        &txn,
        current_user,
        &project,
        "department_grant",
        format!("授权部门 {} 访问项目", department_id),
        json!({ "department_id": department_id, "role": role }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    list_department_grants(db, current_user, project_key).await
}

pub async fn revoke_department_grant(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, department_id: Uuid) -> Result<ProjectDepartmentGrantsResponse, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let grant = project_department_grants::Entity::find()
        .filter(project_department_grants::Column::ProjectId.eq(project.id))
        .filter(project_department_grants::Column::DepartmentId.eq(department_id))
        .filter(project_department_grants::Column::RevokedAt.is_null())
        .one(db)
        .await?
        .ok_or(ProjectError::NotFound)?;
    let now = Utc::now();
    let txn = db.begin().await?;
    let mut active: project_department_grants::ActiveModel = grant.into();
    active.revoked_at = Set(Some(now));
    active.update(&txn).await?;
    write_project_log(
        &txn,
        current_user,
        &project,
        "department_revoke",
        format!("撤销部门 {} 的项目授权", department_id),
        json!({ "department_id": department_id, "revoked_at": now }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    list_department_grants(db, current_user, project_key).await
}

/// 读项目绑定的代码仓库地址。项目成员可见（require_visible），未绑定返回空 view。
pub async fn get_repo(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str) -> Result<ProjectRepoView, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_visible(db, current_user, project.id).await?;
    let row = project_repos::Entity::find_by_id(project.id).one(db).await?;
    Ok(ProjectRepoView {
        remote_url: row.map(|r| r.remote_url),
    })
}

/// 设置/覆盖项目绑定的代码仓库地址。仅管理员可写（require_manager），一个项目一条。
/// upsert：反复保存同一地址不会产生多行，也不改 created_at。
pub async fn set_repo(db: &DatabaseConnection, current_user: &CurrentUser, project_key: &str, request: SetProjectRepoRequest) -> Result<ProjectRepoView, ProjectError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, current_user, project.id).await?;
    let url = request.remote_url.trim();
    if url.is_empty() {
        return Err(ProjectError::InvalidInput("仓库地址不能为空".to_owned()));
    }
    if url.chars().count() > REMOTE_URL_MAX {
        return Err(ProjectError::InvalidInput(format!("仓库地址不能超过 {REMOTE_URL_MAX} 个字符")));
    }
    let now = Utc::now();
    let txn = db.begin().await?;
    match project_repos::Entity::find_by_id(project.id).one(&txn).await? {
        Some(existing) if existing.remote_url != url => {
            let mut active: project_repos::ActiveModel = existing.into();
            active.remote_url = Set(url.to_owned());
            active.updated_at = Set(now);
            active.update(&txn).await?;
        }
        Some(_) => { /* 地址没变：不写库、不写审计 */ }
        None => {
            project_repos::ActiveModel {
                project_id: Set(project.id),
                remote_url: Set(url.to_owned()),
                created_at: Set(now),
                updated_at: Set(now),
            }
            .insert(&txn)
            .await?;
        }
    }
    write_project_log(
        &txn,
        current_user,
        &project,
        "set_repo",
        format!("设置项目 {} 的代码仓库地址", project.project_key),
        json!({ "remote_url": url }),
        None,
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(ProjectRepoView {
        remote_url: Some(url.to_owned()),
    })
}

pub async fn find_project(db: &DatabaseConnection, project_key: &str) -> Result<projects::Model, ProjectError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(ProjectError::NotFound)
}

async fn find_project_any(db: &DatabaseConnection, project_key: &str) -> Result<projects::Model, ProjectError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .one(db)
        .await?
        .ok_or(ProjectError::NotFound)
}

async fn require_visible(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<(), ProjectError> {
    if current_user.system_role.is_super_admin() || authz::visible_project_ids(db, current_user.user_id).await?.contains(&project_id) {
        Ok(())
    } else {
        Err(ProjectError::Forbidden)
    }
}

/// 项目级管理闸门:判定统一走 `authz`,本模块只负责把错误映射成 `ProjectError`。
async fn require_manager(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid) -> Result<(), ProjectError> {
    let role = authz::effective_project_role(db, current_user.system_role, current_user.user_id, project_id).await?;
    authz::require_project_manager(role).map_err(|_| ProjectError::Forbidden)
}

async fn ensure_another_manager(db: &DatabaseConnection, project_id: Uuid, excluded_user_id: Uuid) -> Result<(), ProjectError> {
    let count = project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project_id))
        .filter(project_members::Column::Role.eq("manager"))
        .filter(project_members::Column::RevokedAt.is_null())
        .filter(project_members::Column::UserId.ne(excluded_user_id))
        .count(db)
        .await?;
    if count == 0 {
        return Err(ProjectError::Conflict("项目至少需要保留一名负责人".to_owned()));
    }
    Ok(())
}

pub(crate) async fn ensure_department(db: &DatabaseConnection, department_id: Uuid) -> Result<(), ProjectError> {
    let exists = departments::Entity::find_by_id(department_id).filter(departments::Column::DeletedAt.is_null()).one(db).await?.is_some();
    if exists {
        Ok(())
    } else {
        Err(ProjectError::InvalidInput("部门不存在或已删除".to_owned()))
    }
}

#[allow(clippy::too_many_arguments)]
async fn write_project_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    project: &projects::Model,
    action: &str,
    summary: String,
    diff: serde_json::Value,
    snapshot: Option<serde_json::Value>,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), ProjectError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "project",
            action: action.to_owned(),
            project_id: Some(project.id),
            task_id: None,
            target_type: "project".to_owned(),
            target_id: Some(project.id),
            summary,
            diff: Some(diff),
            snapshot,
            output_snapshot,
            result: None,
        },
    )
    .await?;
    Ok(())
}

pub fn normalize_project_key(value: String) -> Result<String, ProjectError> {
    let key = value.trim().to_ascii_uppercase();
    if key.is_empty() || key.len() > 32 {
        return Err(ProjectError::InvalidInput("项目 Key 不能为空且不能超过 32 个字符".to_owned()));
    }
    if !key.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '-') {
        return Err(ProjectError::InvalidInput("项目 Key 只允许大写字母、数字和短横线".to_owned()));
    }
    Ok(key)
}

fn required_name(value: String) -> Result<String, ProjectError> {
    let name = value.trim();
    if name.is_empty() {
        return Err(ProjectError::InvalidInput("项目名称不能为空".to_owned()));
    }
    if name.chars().count() > 160 {
        return Err(ProjectError::InvalidInput("项目名称不能超过 160 个字符".to_owned()));
    }
    Ok(name.to_owned())
}

fn normalize_department_role(value: String) -> Result<String, ProjectError> {
    let role = value.trim().to_ascii_lowercase();
    if matches!(role.as_str(), "member" | "viewer") {
        Ok(role)
    } else {
        Err(ProjectError::InvalidInput("部门授权 role 只能是 member/viewer；项目负责人请使用显式成员".to_owned()))
    }
}

fn normalize_role(value: String) -> Result<String, ProjectError> {
    let role = value.trim().to_ascii_lowercase();
    if VALID_PROJECT_ROLES.contains(&role.as_str()) {
        Ok(role)
    } else {
        Err(ProjectError::InvalidInput("role 必须是 manager/member/viewer".to_owned()))
    }
}

fn map_unique_project_key(error: sea_orm::DbErr) -> ProjectError {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("project_key") || text.contains("projects_project_key_key") {
        ProjectError::Conflict("项目 Key 已存在".to_owned())
    } else {
        ProjectError::Database(error)
    }
}

impl From<projects::Model> for ProjectView {
    fn from(value: projects::Model) -> Self {
        Self {
            id: value.id,
            project_key: value.project_key,
            name: value.name,
            description: value.description,
            primary_department_id: value.primary_department_id,
            archived_at: value.archived_at,
            deleted_at: value.deleted_at,
            delete_reason: value.delete_reason,
            created_at: value.created_at,
            updated_at: value.updated_at,
            task_number_seed: value.task_number_seed,
            current_period: None,
            repo_url: None,
        }
    }
}
