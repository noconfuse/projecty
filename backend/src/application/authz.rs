use crate::domain::permissions::{EffectiveProjectRole, ProjectRole, SystemRole};
use projecty_entity::project_members;
use sea_orm::{ColumnTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter, Statement};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct ProjectRoleInputs {
    pub system_role: SystemRole,
    pub direct_project_role: Option<ProjectRole>,
    /// 部门层级展开后命中的最高部门授权角色。部门授权只允许 member/viewer，不授予 manager。
    pub department_grant_role: Option<ProjectRole>,
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum AuthorizationError {
    #[error("没有项目读取权限")]
    CannotReadProject,
    #[error("没有任务写入权限")]
    CannotWriteTask,
    #[error("没有项目管理权限")]
    CannotManageProject,
    #[error("只有超级管理员可以执行该操作")]
    SuperAdminRequired,
}

pub fn compute_effective_project_role(input: &ProjectRoleInputs) -> EffectiveProjectRole {
    if input.system_role.is_super_admin() {
        return EffectiveProjectRole::SuperAdmin;
    }
    let direct = input.direct_project_role.map(EffectiveProjectRole::from).unwrap_or(EffectiveProjectRole::None);
    let department = input.department_grant_role.map(EffectiveProjectRole::from).unwrap_or(EffectiveProjectRole::None);
    EffectiveProjectRole::strongest(direct, department)
}

/// 解析用户在项目上的有效角色:直接授权 + 部门授权(经部门层级展开)取最强。
/// 各模块(任务/wiki 等)统一用此口径;超管旁路由调用方在入口处处理。
pub async fn resolve_effective_project_role(db: &DatabaseConnection, user_id: Uuid, project_id: Uuid) -> Result<EffectiveProjectRole, sea_orm::DbErr> {
    let member = project_members::Entity::find()
        .filter(project_members::Column::ProjectId.eq(project_id))
        .filter(project_members::Column::UserId.eq(user_id))
        .filter(project_members::Column::RevokedAt.is_null())
        .one(db)
        .await?;
    let direct = member.and_then(|value| parse_project_role(&value.role));
    let department = department_grant_role(db, user_id, project_id).await?;
    Ok(compute_effective_project_role(&ProjectRoleInputs {
        system_role: SystemRole::User,
        direct_project_role: direct,
        department_grant_role: department,
    }))
}

/// 当前用户在某项目上的**有效角色**，含超管旁路。
///
/// 各模块统一走这个入口，不要再自己写 `if system_role.is_super_admin() { .. }`
/// 或直接查 `project_members`：
/// - `resolve_effective_project_role` 内部固定传 `SystemRole::User`，**不返回 `SuperAdmin`**，
///   所以超管旁路必须在这里做；
/// - DB 错误原样返回，由调用方映射到自己的错误类型 —— 别把数据库故障吞成 `Forbidden`。
pub async fn effective_project_role(db: &DatabaseConnection, system_role: SystemRole, user_id: Uuid, project_id: Uuid) -> Result<EffectiveProjectRole, sea_orm::DbErr> {
    if system_role.is_super_admin() {
        return Ok(EffectiveProjectRole::SuperAdmin);
    }
    resolve_effective_project_role(db, user_id, project_id).await
}

/// 项目可见性布尔判定：有效角色含读取权即可见（超管旁路含在内）。
///
/// stats / work_logs 等只需布尔判断的场景统一走此入口，不要再写私有的
/// 逐对循环 department_closure 副本（那是 N+1）。DB 错误原样返回。
pub async fn can_access_project(db: &DatabaseConnection, system_role: SystemRole, user_id: Uuid, project_id: Uuid) -> Result<bool, sea_orm::DbErr> {
    Ok(effective_project_role(db, system_role, user_id, project_id).await?.can_read_project())
}

/// 用户**可见**的项目 id 集合：直接成员 ∪ 部门授权（沿部门层级展开）。
///
/// ⚠️ 语义是「可见」而不是「所属」—— **软删项目不在集合内**。
/// 这个差别是实打实的：跨项目任务列表（`tasks`）用它兜底时，其自身查询只过滤了
/// `tasks.deleted_at`，若不在这里排掉软删项目，已删项目的任务会漏出来。
/// 原先三份实现（`tasks` / `projects` / `search`）里只有 `tasks` 那份带了
/// `p.deleted_at IS NULL` —— 统一到严格版对另外三处是无副作用的：
/// `projects` 列表与 `search` 各自查询本来就过滤软删；`projects::require_visible`
/// 前面必跟 `find_project`（已过滤），软删项目根本走不到它。
///
/// DB 错误原样返回，由调用方映射到自己的错误类型。
pub async fn visible_project_ids(db: &DatabaseConnection, user_id: Uuid) -> Result<Vec<Uuid>, sea_orm::DbErr> {
    #[derive(Debug, FromQueryResult)]
    struct VisibleProjectIdRow {
        id: Uuid,
    }
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT DISTINCT p.id FROM projects p WHERE p.deleted_at IS NULL AND (p.id IN (SELECT pm.project_id FROM project_members pm WHERE pm.user_id = $1 AND pm.revoked_at IS NULL) OR p.id IN (SELECT pdg.project_id FROM project_department_grants pdg JOIN department_closure dc ON dc.ancestor_id = pdg.department_id JOIN user_departments ud ON ud.department_id = dc.descendant_id WHERE ud.user_id = $1 AND pdg.revoked_at IS NULL AND ud.revoked_at IS NULL))",
        [user_id.into()],
    );
    Ok(VisibleProjectIdRow::find_by_statement(statement).all(db).await?.into_iter().map(|row| row.id).collect())
}

/// 回收站「项目」tab 的可见性：已软删、且当前用户仍是**直接 manager** 的项目 id。
///
/// `visible_project_ids` 刻意把软删项目排除在外（跨项目任务列表要防漏出已删项目），
/// 但回收站反过来只看软删项目 —— 直接复用它会导致非超管的「项目」tab 永远空白：
/// 「删了项目 → 用同 Key 新建报冲突 → 提示去回收站恢复 → 回收站里根本看不到」。
/// 恢复接口 `restore` 的闸门是 `require_manager`（部门授权不授予 manager，
/// 见 `ProjectRoleInputs` 注释），所以这里也只认 project_members 的 manager，两边口径一致。
pub async fn deleted_manager_project_ids(db: &DatabaseConnection, user_id: Uuid) -> Result<Vec<Uuid>, sea_orm::DbErr> {
    #[derive(Debug, FromQueryResult)]
    struct DeletedManagerProjectIdRow {
        id: Uuid,
    }
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT p.id FROM projects p JOIN project_members pm ON pm.project_id = p.id WHERE p.deleted_at IS NOT NULL AND pm.user_id = $1 AND pm.role = 'manager' AND pm.revoked_at IS NULL",
        [user_id.into()],
    );
    Ok(DeletedManagerProjectIdRow::find_by_statement(statement).all(db).await?.into_iter().map(|row| row.id).collect())
}

fn parse_project_role(value: &str) -> Option<ProjectRole> {
    match value {
        "manager" => Some(ProjectRole::Manager),
        "member" => Some(ProjectRole::Member),
        "viewer" => Some(ProjectRole::Viewer),
        _ => None,
    }
}

#[derive(Debug, FromQueryResult)]
struct DepartmentGrantRole {
    role: String,
}

async fn department_grant_role(db: &DatabaseConnection, user_id: Uuid, project_id: Uuid) -> Result<Option<ProjectRole>, sea_orm::DbErr> {
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pdg.role FROM project_department_grants pdg JOIN department_closure dc ON dc.ancestor_id = pdg.department_id JOIN user_departments ud ON ud.department_id = dc.descendant_id WHERE pdg.project_id = $1 AND ud.user_id = $2 AND pdg.revoked_at IS NULL AND ud.revoked_at IS NULL ORDER BY CASE pdg.role WHEN 'member' THEN 2 WHEN 'viewer' THEN 1 ELSE 0 END DESC LIMIT 1",
        [project_id.into(), user_id.into()],
    );
    Ok(DepartmentGrantRole::find_by_statement(statement).one(db).await?.and_then(|value| parse_project_role(&value.role)))
}

/// 项目「有效成员数」：显式未撤销成员 ∪ 部门授权沿 `department_closure` 向下展开的成员，
/// 去重。与 `visible_project_ids`（谁**可见**这个项目）和 `projects::list_members`（成员列表）
/// 同源 —— 统计口径不该比成员列表少人。
///
/// ⚠️ 纯按 `project_id` 查，不接 `CurrentUser`：成员数是项目属性，不能因「谁在查」而变化
/// （超管看任何项目都该得到同一个数）。权限门槛由调用方（如 `stats::project_summary`）先做。
#[derive(Debug, FromQueryResult)]
struct EffectiveMemberCountRow {
    cnt: i64,
}

pub async fn count_effective_members(db: &DatabaseConnection, project_id: Uuid) -> Result<u64, sea_orm::DbErr> {
    let stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(DISTINCT user_id) AS cnt FROM (
            SELECT pm.user_id FROM project_members pm WHERE pm.project_id = $1 AND pm.revoked_at IS NULL
            UNION
            SELECT ud.user_id FROM project_department_grants pdg
                JOIN department_closure dc ON dc.ancestor_id = pdg.department_id
                JOIN user_departments ud ON ud.department_id = dc.descendant_id
                JOIN users u ON u.id = ud.user_id
            WHERE pdg.project_id = $1 AND pdg.revoked_at IS NULL AND ud.revoked_at IS NULL AND u.deleted_at IS NULL
        ) effective",
        [project_id.into()],
    );
    Ok(EffectiveMemberCountRow::find_by_statement(stmt).one(db).await?.map(|r| r.cnt as u64).unwrap_or(0))
}

pub fn require_project_read(role: EffectiveProjectRole) -> Result<(), AuthorizationError> {
    role.can_read_project().then_some(()).ok_or(AuthorizationError::CannotReadProject)
}
pub fn require_task_write(role: EffectiveProjectRole) -> Result<(), AuthorizationError> {
    (role.can_create_task() && role.can_delete_task() && role.can_change_task_status())
        .then_some(())
        .ok_or(AuthorizationError::CannotWriteTask)
}
pub fn require_project_manager(role: EffectiveProjectRole) -> Result<(), AuthorizationError> {
    role.can_manage_project().then_some(()).ok_or(AuthorizationError::CannotManageProject)
}
pub fn require_super_admin(system_role: SystemRole) -> Result<(), AuthorizationError> {
    system_role.is_super_admin().then_some(()).ok_or(AuthorizationError::SuperAdminRequired)
}
