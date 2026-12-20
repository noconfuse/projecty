//! 部门树、闭包表、用户多部门关系和父部门可见性的应用服务。

use chrono::{DateTime, Utc};
use projecty_entity::{departments, projects, user_departments, users};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, QueryOrder, Set, Statement, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::domain::permissions::SystemRole;
use crate::http::extractors::CurrentUser;
use crate::modules::projects::service::ProjectView;

#[derive(Debug, thiserror::Error)]
pub enum DepartmentError {
    #[error("部门不存在")]
    NotFound,
    #[error("只有超级管理员可以管理部门")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("当前操作不允许：{0}")]
    Conflict(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("数据序列化错误：{0}")]
    Serialization(#[from] serde_json::Error),
}

#[derive(Debug, Deserialize)]
pub struct ListDepartmentsQuery {
    pub include_deleted: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct CreateDepartmentRequest {
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub code: String,
    pub sort_order: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateDepartmentRequest {
    pub name: Option<String>,
    pub code: Option<String>,
    pub sort_order: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteDepartmentRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DepartmentView {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub code: String,
    pub sort_order: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    /// 从根到当前部门的路径, [根 code, ..., 当前 code]
    pub path_codes: Vec<String>,
    /// 从根到当前部门的路径, [根 name, ..., 当前 name]
    pub path_names: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DepartmentListResponse {
    pub items: Vec<DepartmentView>,
}

#[derive(Debug, Serialize)]
pub struct DepartmentProjectsResponse {
    pub department_id: Uuid,
    pub items: Vec<ProjectView>,
}

#[derive(Debug, Serialize)]
pub struct DepartmentMemberView {
    pub user_id: Uuid,
    pub account: String,
    pub display_name: String,
    pub system_role: String,
    pub is_active: bool,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct DepartmentMembersResponse {
    pub department_id: Uuid,
    pub items: Vec<DepartmentMemberView>,
}

/// 组织架构全量视图里的一个成员：`DepartmentMemberView` + **它属于哪个部门**。
///
/// 单独一个类型是因为全量视图要把所有部门的成员平铺在**一个数组**里
/// （前端按 `department_id` 分桶挂到树上），而不是一个部门一个响应。
#[derive(Debug, Serialize)]
pub struct OrgMemberView {
    pub department_id: Uuid,
    pub user_id: Uuid,
    pub account: String,
    pub display_name: String,
    pub system_role: String,
    pub is_active: bool,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct OrgTreeResponse {
    /// 全部活跃部门（**扁平**、带 `parent_id` 与 `path_names`），树由前端自己拼。
    pub departments: Vec<DepartmentView>,
    /// 上述部门的**直属**成员（只含未撤销的关系；逻辑删除的用户已剔除）。
    /// ⚠️ 含 `is_active = false` 的人 —— 调用方自己决定要不要显示。
    pub members: Vec<OrgMemberView>,
}

#[derive(Debug, FromQueryResult)]
struct DepartmentIdRow {
    id: Uuid,
}

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, query: &ListDepartmentsQuery) -> Result<DepartmentListResponse, DepartmentError> {
    let include_deleted = query.include_deleted.unwrap_or(false);
    let mut statement = departments::Entity::find()
        .order_by_asc(departments::Column::SortOrder)
        .order_by_asc(departments::Column::Name)
        .order_by_asc(departments::Column::Id);
    if !include_deleted {
        statement = statement.filter(departments::Column::DeletedAt.is_null());
    }
    if !current_user.system_role.is_super_admin() {
        let ids = visible_department_ids(db, current_user.user_id, include_deleted).await?;
        if ids.is_empty() {
            return Ok(DepartmentListResponse { items: vec![] });
        }
        statement = statement.filter(departments::Column::Id.is_in(ids));
    }
    let models = statement.all(db).await?;
    let items = enrich_with_path(db, models).await?;
    Ok(DepartmentListResponse { items })
}

/// 我直接所属的部门(活跃成员关系,不含子孙部门),供创建部门文档时选择归属部门。
pub async fn mine(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<DepartmentListResponse, DepartmentError> {
    let ids: Vec<Uuid> = user_departments::Entity::find()
        .filter(user_departments::Column::UserId.eq(current_user.user_id))
        .filter(user_departments::Column::RevokedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.department_id)
        .collect();
    if ids.is_empty() {
        return Ok(DepartmentListResponse { items: vec![] });
    }
    let models = departments::Entity::find()
        .filter(departments::Column::Id.is_in(ids))
        .filter(departments::Column::DeletedAt.is_null())
        .order_by_asc(departments::Column::SortOrder)
        .order_by_asc(departments::Column::Name)
        .all(db)
        .await?;
    let items = enrich_with_path(db, models).await?;
    Ok(DepartmentListResponse { items })
}

/// 组织架构**全量**视图：所有活跃部门 + 每个部门的直属成员。
///
/// ⚠️ 可见性与 `list` / `members` **刻意不同** —— 那两个把非超管限制在「我所属的部门
///    及其所有下级」，本接口**任何登录用户**都能拿到全公司。这是产品决定
///    （2026-10-08 用户拍板：组织架构对所有人可见），唯一用途是授权选择器。
/// ⚠️ **别拿它替换 `list`**：语义不同 —— `list` 回答「我能看的部门」，
///    本接口回答「公司有哪些部门」。前端也别混用。
pub async fn org_tree(db: &DatabaseConnection, _current_user: &CurrentUser) -> Result<OrgTreeResponse, DepartmentError> {
    let models = departments::Entity::find()
        .filter(departments::Column::DeletedAt.is_null())
        .order_by_asc(departments::Column::SortOrder)
        .order_by_asc(departments::Column::Name)
        .order_by_asc(departments::Column::Id)
        .all(db)
        .await?;
    let departments = enrich_with_path(db, models).await?;
    let active_ids: std::collections::HashSet<Uuid> = departments.iter().map(|d| d.id).collect();

    // 全量成员关系一次取回，再在内存里关联用户 —— 一个部门一个查询的话，
    // 前端要发 N 个请求（选择器一打开就是几十个）。
    let memberships: Vec<_> = user_departments::Entity::find()
        .filter(user_departments::Column::RevokedAt.is_null())
        .order_by_desc(user_departments::Column::JoinedAt)
        .order_by_desc(user_departments::Column::UserId)
        .all(db)
        .await?
        .into_iter()
        // 已删除部门的成员关系留着也没用（前端挂不到树上）
        .filter(|m| active_ids.contains(&m.department_id))
        .collect();
    if memberships.is_empty() {
        return Ok(OrgTreeResponse { departments, members: vec![] });
    }
    let user_ids: Vec<Uuid> = memberships.iter().map(|m| m.user_id).collect();
    let active_users = users::Entity::find()
        .filter(users::Column::Id.is_in(user_ids))
        .filter(users::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let members = memberships
        .iter()
        .filter_map(|membership| {
            active_users.iter().find(|user| user.id == membership.user_id).map(|user| OrgMemberView {
                department_id: membership.department_id,
                user_id: user.id,
                account: user.account.clone(),
                display_name: user.display_name.clone(),
                system_role: user.system_role.clone(),
                is_active: user.is_active,
                joined_at: membership.joined_at,
            })
        })
        .collect();
    Ok(OrgTreeResponse { departments, members })
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, request: CreateDepartmentRequest) -> Result<DepartmentView, DepartmentError> {
    require_admin(current_user)?;
    let name = required_name(request.name)?;
    let code = normalize_code(request.code)?;
    if let Some(parent_id) = request.parent_id {
        find_active_department(db, parent_id).await?;
    }
    let now = Utc::now();
    let txn = db.begin().await?;
    let department = departments::ActiveModel {
        id: Set(Uuid::now_v7()),
        parent_id: Set(request.parent_id),
        name: Set(name),
        code: Set(code),
        sort_order: Set(request.sort_order.unwrap_or(0)),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&txn)
    .await
    .map_err(map_unique_code)?;
    let id = department.id;
    // 不管有没有 parent, 先插 self-row
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO department_closure (ancestor_id, descendant_id, depth) VALUES ($1, $2, 0)",
        [id.into(), id.into()],
    ))
    .await?;
    // 如果有 parent, 追加祖先链 (parent 的 closure rows, depth+1)
    if let Some(parent_id) = department.parent_id {
        let result = DepartmentClosureRow::find_by_statement(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT ancestor_id, depth FROM department_closure WHERE descendant_id = $1",
            [parent_id.into()],
        ))
        .all(&txn)
        .await?;
        for row in result {
            txn.execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "INSERT INTO department_closure (ancestor_id, descendant_id, depth) VALUES ($1, $2, $3)",
                [row.ancestor_id.into(), id.into(), (row.depth + 1).into()],
            ))
            .await?;
        }
    }
    write_department_log(
        &txn,
        current_user,
        &department,
        "create",
        format!("创建部门 {}", department.name),
        json!({ "code": department.code, "parent_id": department.parent_id }),
        Some(serde_json::to_value(&department)?),
        serde_json::to_value(&department).ok(),
    )
    .await?;
    txn.commit().await?;
    let mut enriched = enrich_with_path(db, vec![department]).await?;
    Ok(enriched.remove(0))
}

pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, department_id: Uuid, request: UpdateDepartmentRequest) -> Result<DepartmentView, DepartmentError> {
    require_admin(current_user)?;
    let department = find_active_department(db, department_id).await?;
    let old = serde_json::to_value(&department)?;
    let mut active: departments::ActiveModel = department.clone().into();
    let mut diff = serde_json::Map::new();
    if let Some(name) = request.name {
        let name = required_name(name)?;
        active.name = Set(name.clone());
        diff.insert("name".to_owned(), json!(name));
    }
    if let Some(code) = request.code {
        let code = normalize_code(code)?;
        active.code = Set(code.clone());
        diff.insert("code".to_owned(), json!(code));
    }
    if let Some(sort_order) = request.sort_order {
        active.sort_order = Set(sort_order);
        diff.insert("sort_order".to_owned(), json!(sort_order));
    }
    if diff.is_empty() {
        let mut enriched = enrich_with_path(db, vec![department]).await?;
        return Ok(enriched.remove(0));
    }
    let now = Utc::now();
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    let updated = active.update(&txn).await.map_err(map_unique_code)?;
    write_department_log(
        &txn,
        current_user,
        &updated,
        "update",
        format!("更新部门 {}", updated.name),
        serde_json::Value::Object(diff),
        Some(old),
        serde_json::to_value(&updated).ok(),
    )
    .await?;
    txn.commit().await?;
    let mut enriched = enrich_with_path(db, vec![updated]).await?;
    Ok(enriched.remove(0))
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, department_id: Uuid, request: DeleteDepartmentRequest) -> Result<(), DepartmentError> {
    require_admin(current_user)?;
    let department = find_active_department(db, department_id).await?;
    let child_count = departments::Entity::find()
        .filter(departments::Column::ParentId.eq(department_id))
        .filter(departments::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    if child_count > 0 {
        return Err(DepartmentError::Conflict("部门仍有未删除的子部门，不能删除".to_owned()));
    }
    let project_count = projects::Entity::find()
        .filter(projects::Column::PrimaryDepartmentId.eq(department_id))
        .filter(projects::Column::DeletedAt.is_null())
        .count(db)
        .await?;
    if project_count > 0 {
        return Err(DepartmentError::Conflict("部门仍关联有效项目，不能删除".to_owned()));
    }
    let old = serde_json::to_value(&department)?;
    let now = Utc::now();
    let mut active: departments::ActiveModel = department.into();
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.delete_reason = Set(request.reason.clone());
    active.updated_at = Set(now);
    let txn = db.begin().await?;
    let deleted = active.update(&txn).await?;
    write_department_log(
        &txn,
        current_user,
        &deleted,
        "logical_delete",
        format!("逻辑删除部门 {}", deleted.name),
        json!({ "deleted_at": now, "deleted_by": current_user.user_id, "reason": request.reason }),
        Some(old),
        serde_json::to_value(&deleted).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

pub async fn projects(db: &DatabaseConnection, current_user: &CurrentUser, department_id: Uuid) -> Result<DepartmentProjectsResponse, DepartmentError> {
    find_active_department(db, department_id).await?;
    if !current_user.system_role.is_super_admin() && !visible_department_ids(db, current_user.user_id, false).await?.contains(&department_id) {
        return Err(DepartmentError::Forbidden);
    }
    let department_ids = descendant_department_ids(db, department_id).await?;
    let items = projects::Entity::find()
        .filter(projects::Column::PrimaryDepartmentId.is_in(department_ids))
        .filter(projects::Column::DeletedAt.is_null())
        .order_by_desc(projects::Column::UpdatedAt)
        .order_by_desc(projects::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(DepartmentProjectsResponse { department_id, items })
}

/// 直属成员列表:成员按加入时间倒序,用户被逻辑删除后自动从列表隐藏(关系仍在,便于恢复)。
///
/// ⚠️ **2026-10-08 起不再按部门可见范围收口**（此前与 `projects` 同一套规则）。
/// 部门成员是「公司通讯录」级信息,与 `org-tree` 同一口径 —— 后者本来就已把**全公司**成员
/// 发给任何登录用户,所以这里放开**不构成新暴露**。
/// 放开的原因:部门详情页在侧栏「工作台」里**对全员可见**,非超管点进别的部门要能看到员工表。
/// ⚠️ **`projects` 端点仍然收口** —— 项目有自己的一套权限,不属于「组织架构」。
pub async fn members(db: &DatabaseConnection, _current_user: &CurrentUser, department_id: Uuid) -> Result<DepartmentMembersResponse, DepartmentError> {
    find_active_department(db, department_id).await?;
    let memberships = user_departments::Entity::find()
        .filter(user_departments::Column::DepartmentId.eq(department_id))
        .filter(user_departments::Column::RevokedAt.is_null())
        .order_by_desc(user_departments::Column::JoinedAt)
        .order_by_desc(user_departments::Column::UserId)
        .all(db)
        .await?;
    if memberships.is_empty() {
        return Ok(DepartmentMembersResponse { department_id, items: vec![] });
    }
    let user_ids: Vec<Uuid> = memberships.iter().map(|membership| membership.user_id).collect();
    let active_users = users::Entity::find()
        .filter(users::Column::Id.is_in(user_ids))
        .filter(users::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let items = memberships
        .iter()
        .filter_map(|membership| {
            active_users.iter().find(|user| user.id == membership.user_id).map(|user| DepartmentMemberView {
                user_id: user.id,
                account: user.account.clone(),
                display_name: user.display_name.clone(),
                system_role: user.system_role.clone(),
                is_active: user.is_active,
                joined_at: membership.joined_at,
            })
        })
        .collect();
    Ok(DepartmentMembersResponse { department_id, items })
}

fn require_admin(current_user: &CurrentUser) -> Result<(), DepartmentError> {
    if current_user.system_role == SystemRole::SuperAdmin {
        Ok(())
    } else {
        Err(DepartmentError::Forbidden)
    }
}

async fn find_active_department(db: &DatabaseConnection, id: Uuid) -> Result<departments::Model, DepartmentError> {
    departments::Entity::find_by_id(id)
        .filter(departments::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(DepartmentError::NotFound)
}

async fn visible_department_ids(db: &DatabaseConnection, user_id: Uuid, include_deleted: bool) -> Result<Vec<Uuid>, DepartmentError> {
    let deleted_filter = if include_deleted { "" } else { "AND d.deleted_at IS NULL" };
    let sql = format!(
        "SELECT DISTINCT d.id FROM departments d JOIN department_closure dc ON dc.descendant_id = d.id JOIN user_departments ud ON ud.department_id = dc.ancestor_id WHERE ud.user_id = $1 AND ud.revoked_at IS NULL {deleted_filter}"
    );
    Ok(DepartmentIdRow::find_by_statement(Statement::from_sql_and_values(DatabaseBackend::Postgres, &sql, [user_id.into()]))
        .all(db)
        .await?
        .into_iter()
        .map(|row| row.id)
        .collect())
}

async fn descendant_department_ids(db: &DatabaseConnection, department_id: Uuid) -> Result<Vec<Uuid>, DepartmentError> {
    Ok(DepartmentIdRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT descendant_id AS id FROM department_closure WHERE ancestor_id = $1",
        [department_id.into()],
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|row| row.id)
    .collect())
}

#[derive(Debug, FromQueryResult)]
struct DepartmentClosureRow {
    ancestor_id: Uuid,
    depth: i32,
}

#[allow(clippy::too_many_arguments)]
async fn write_department_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    department: &departments::Model,
    action: &str,
    summary: String,
    diff: serde_json::Value,
    snapshot: Option<serde_json::Value>,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), DepartmentError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "department",
            action: action.to_owned(),
            project_id: None,
            task_id: None,
            target_type: "department".to_owned(),
            target_id: Some(department.id),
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

fn required_name(value: String) -> Result<String, DepartmentError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 120 {
        return Err(DepartmentError::InvalidInput("部门名称不能为空且不能超过 120 个字符".to_owned()));
    }
    Ok(value.to_owned())
}

fn normalize_code(value: String) -> Result<String, DepartmentError> {
    let value = value.trim().to_ascii_uppercase();
    if value.is_empty() || value.len() > 64 || !value.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '-' || ch == '_') {
        return Err(DepartmentError::InvalidInput("部门编码不能为空，且只允许字母、数字、短横线和下划线".to_owned()));
    }
    Ok(value)
}

fn map_unique_code(error: sea_orm::DbErr) -> DepartmentError {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("code") || text.contains("departments_code_key") {
        DepartmentError::Conflict("部门编码已存在".to_owned())
    } else {
        DepartmentError::Database(error)
    }
}

/// 单个 model -> DepartmentView (无路径, 用于 create/update 快速返回)
fn build_view(m: departments::Model, path_codes: Vec<String>, path_names: Vec<String>) -> DepartmentView {
    DepartmentView {
        id: m.id,
        parent_id: m.parent_id,
        name: m.name,
        code: m.code,
        sort_order: m.sort_order,
        created_at: m.created_at,
        updated_at: m.updated_at,
        deleted_at: m.deleted_at,
        path_codes,
        path_names,
    }
}

/// 为 department 批量构建路径. 复用 list 里的 closure 逻辑.
async fn enrich_with_path(db: &DatabaseConnection, models: Vec<departments::Model>) -> Result<Vec<DepartmentView>, DepartmentError> {
    if models.is_empty() {
        return Ok(vec![]);
    }
    let all_ids: Vec<Uuid> = models.iter().map(|m| m.id).collect();
    use projecty_entity::department_closure;
    let closure_rows = department_closure::Entity::find()
        .filter(department_closure::Column::DescendantId.is_in(all_ids.clone()))
        .all(db)
        .await?;

    let ancestor_ids: Vec<Uuid> = closure_rows.iter().map(|r| r.ancestor_id).collect();
    let mut all_models = models.clone();
    let known_ids: std::collections::HashSet<Uuid> = models.iter().map(|m| m.id).collect();
    let missing_ids: Vec<Uuid> = ancestor_ids.into_iter().filter(|id| !known_ids.contains(id)).collect();
    if !missing_ids.is_empty() {
        let ancestors = departments::Entity::find().filter(departments::Column::Id.is_in(missing_ids)).all(db).await?;
        all_models.extend(ancestors);
    }
    let id_map: std::collections::HashMap<Uuid, &departments::Model> = all_models.iter().map(|m| (m.id, m)).collect();

    let mut rows_by_desc: std::collections::HashMap<Uuid, Vec<&department_closure::Model>> = std::collections::HashMap::new();
    for row in &closure_rows {
        rows_by_desc.entry(row.descendant_id).or_default().push(row);
    }
    for rows in rows_by_desc.values_mut() {
        rows.sort_by_key(|b| std::cmp::Reverse(b.depth)); // 降序: depth 最大的=根, 最小的=自己
    }

    let items = models
        .into_iter()
        .map(|m| {
            let (codes, names) = match rows_by_desc.get(&m.id) {
                Some(rows) if !rows.is_empty() => {
                    let mut codes = Vec::new();
                    let mut names = Vec::new();
                    for row in rows {
                        if let Some(ancestor) = id_map.get(&row.ancestor_id) {
                            codes.push(ancestor.code.clone());
                            names.push(ancestor.name.clone());
                        }
                    }
                    (codes, names)
                }
                _ => (vec![m.code.clone()], vec![m.name.clone()]),
            };
            build_view(m, codes, names)
        })
        .collect();
    Ok(items)
}
