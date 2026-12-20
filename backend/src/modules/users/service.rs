//! 用户管理：超级管理员创建/维护员工账号、部门归属与 Excel 批量导入。

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use projecty_entity::{departments, jwt_refresh_tokens, user_departments, users};
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::domain::permissions::SystemRole;
use crate::http::extractors::CurrentUser;
use crate::modules::auth::service::hash_password;

#[derive(Debug, thiserror::Error)]
pub enum UserError {
    #[error("只有超级管理员可以管理用户")]
    Forbidden,
    #[error("用户不存在")]
    NotFound,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("当前操作不允许：{0}")]
    Conflict(String),
    #[error("数据库错误：{0}")]
    Database(#[from] DbErr),
    #[error("数据序列化错误：{0}")]
    Serialization(#[from] serde_json::Error),
    #[error("Excel 处理失败：{0}")]
    Excel(String),
}

#[derive(Debug, Serialize)]
pub struct DepartmentBrief {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct UserView {
    pub id: Uuid,
    pub account: String,
    pub display_name: String,
    pub system_role: SystemRole,
    pub is_active: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub departments: Vec<DepartmentBrief>,
}

#[derive(Debug, Serialize)]
pub struct UserListResponse {
    pub items: Vec<UserView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    /// 满足筛选条件的**总数**（不受分页影响）。`has_more` 只够翻页，
    /// 界面上「共 N 个用户」得有它才算得出来。
    pub total: u64,
}

/// 文档正文 `@人` 的候选项（docs/15 §9.7）。
///
/// ⚠️ **故意只有两个字段** —— 这个接口是「任何登录用户」都能调的，
///    不能顺手变成通讯录。要看账号/角色/部门走 `GET /users`（那个要超管）。
#[derive(Debug, Serialize)]
pub struct MentionableUser {
    pub id: Uuid,
    pub display_name: String,
}

#[derive(Debug, Serialize)]
pub struct MentionableListResponse {
    pub items: Vec<MentionableUser>,
}

#[derive(Debug, Deserialize)]
pub struct ListUsersQuery {
    pub search: Option<String>,
    pub department_id: Option<Uuid>,
    pub include_inactive: Option<bool>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

impl ListUsersQuery {
    fn normalized(&self) -> (u64, u64) {
        let page = self.page.unwrap_or(1).max(1);
        let page_size = self.page_size.unwrap_or(30).clamp(1, 100);
        (page, page_size)
    }
}

/// 「按名字找人」的查询参数：`GET /users/search`。
#[derive(Debug, Deserialize)]
pub struct SearchPeopleQuery {
    pub keyword: Option<String>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

/// 找人的结果项：只有定位一个人所必需的三个字段。
///
/// ⚠️ 故意**不含** `system_role` / `is_active` / 部门 —— 那些是用户管理视角的信息，
///    这个接口给的是「派活时选谁」。要全量名录请用超管的 `GET /users`。
#[derive(Debug, Serialize)]
pub struct PeopleUser {
    pub id: Uuid,
    pub display_name: String,
    pub account: String,
}

#[derive(Debug, Serialize)]
pub struct PeopleListResponse {
    pub items: Vec<PeopleUser>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}

#[derive(Debug)]
pub struct NewUser {
    pub account: String,
    pub password: String,
    pub display_name: String,
    pub system_role: SystemRole,
    pub user_type: String,
    pub department_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub account: String,
    pub password: String,
    pub display_name: String,
    pub system_role: Option<SystemRole>,
    pub user_type: Option<String>,
    pub department_ids: Option<Vec<Uuid>>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    pub is_active: Option<bool>,
    pub password: Option<String>,
    pub department_ids: Option<Vec<Uuid>>,
}

/// `DELETE /users/{user_id}?reason=…` 的可选入参。
#[derive(Debug, Deserialize, Default)]
pub struct DeleteUserQuery {
    /// 可选：删除原因。落到 `users.delete_reason`，审计日志里也带一份。
    pub reason: Option<String>,
}

#[derive(Debug)]
pub struct ImportRow {
    pub account: String,
    pub display_name: String,
    pub department_names: Vec<String>,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct ImportRowResult {
    pub row_number: u64,
    pub account: String,
    pub success: bool,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct ImportReport {
    pub total: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub rows: Vec<ImportRowResult>,
}

fn require_admin(current_user: &CurrentUser) -> Result<(), UserError> {
    if current_user.system_role.is_super_admin() { Ok(()) } else { Err(UserError::Forbidden) }
}

fn system_role_str(role: SystemRole) -> &'static str {
    match role {
        SystemRole::SuperAdmin => "super_admin",
        SystemRole::User => "user",
    }
}

fn normalize_account(raw: &str) -> Result<String, UserError> {
    let account = raw.trim().to_owned();
    let length = account.chars().count();
    if !(2..=64).contains(&length) {
        return Err(UserError::InvalidInput("账号长度需在 2-64 个字符之间".to_owned()));
    }
    Ok(account)
}

fn normalize_display_name(raw: &str) -> Result<String, UserError> {
    let display_name = raw.trim().to_owned();
    if display_name.is_empty() || display_name.chars().count() > 80 {
        return Err(UserError::InvalidInput("姓名不能为空且不超过 80 个字符".to_owned()));
    }
    Ok(display_name)
}

fn validate_password(raw: &str) -> Result<(), UserError> {
    let length = raw.chars().count();
    if !(8..=128).contains(&length) {
        return Err(UserError::InvalidInput("密码长度需在 8-128 个字符之间".to_owned()));
    }
    Ok(())
}

fn map_unique_account(error: DbErr) -> UserError {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("account") || text.contains("users_account_key") {
        UserError::Conflict("账号已存在".to_owned())
    } else {
        UserError::Database(error)
    }
}

async fn write_user_log(
    txn: &sea_orm::DatabaseTransaction,
    actor: &CurrentUser,
    user_id: Uuid,
    action: &str,
    summary: String,
    diff: serde_json::Value,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), UserError> {
    crate::modules::audit::writer::insert(
        txn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "users",
            action: action.to_owned(),
            project_id: None,
            task_id: None,
            target_type: "user".to_owned(),
            target_id: Some(user_id),
            summary,
            diff: Some(diff),
            snapshot: None,
            output_snapshot,
            result: None,
        },
    )
    .await?;
    Ok(())
}

async fn load_active_departments(db: &DatabaseConnection, department_ids: &[Uuid]) -> Result<Vec<departments::Model>, UserError> {
    let mut ids = department_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let found = departments::Entity::find()
        .filter(departments::Column::Id.is_in(ids.clone()))
        .filter(departments::Column::DeletedAt.is_null())
        .order_by_asc(departments::Column::SortOrder)
        .all(db)
        .await?;
    if found.len() != ids.len() {
        return Err(UserError::InvalidInput("部分部门不存在或已删除".to_owned()));
    }
    Ok(found)
}

async fn load_department_index(db: &DatabaseConnection) -> Result<HashMap<String, departments::Model>, UserError> {
    let all = departments::Entity::find().filter(departments::Column::DeletedAt.is_null()).all(db).await?;
    Ok(all.into_iter().map(|department| (department.name.trim().to_owned(), department)).collect())
}

async fn attach_departments(db: &DatabaseConnection, models: Vec<users::Model>) -> Result<Vec<UserView>, UserError> {
    if models.is_empty() {
        return Ok(vec![]);
    }
    let user_ids: Vec<Uuid> = models.iter().map(|user| user.id).collect();
    let memberships = user_departments::Entity::find()
        .filter(user_departments::Column::UserId.is_in(user_ids))
        .filter(user_departments::Column::RevokedAt.is_null())
        .all(db)
        .await?;
    let department_ids: Vec<Uuid> = memberships.iter().map(|membership| membership.department_id).collect();
    let department_map: HashMap<Uuid, String> = if department_ids.is_empty() {
        HashMap::new()
    } else {
        departments::Entity::find()
            .filter(departments::Column::Id.is_in(department_ids))
            .filter(departments::Column::DeletedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|department| (department.id, department.name))
            .collect()
    };
    let mut membership_map: HashMap<Uuid, Vec<DepartmentBrief>> = HashMap::new();
    for membership in memberships {
        if let Some(name) = department_map.get(&membership.department_id) {
            membership_map.entry(membership.user_id).or_default().push(DepartmentBrief {
                id: membership.department_id,
                name: name.clone(),
            });
        }
    }
    let mut views = Vec::with_capacity(models.len());
    for user in models {
        let system_role = parse_role(&user.system_role)?;
        views.push(UserView {
            departments: membership_map.remove(&user.id).unwrap_or_default(),
            id: user.id,
            account: user.account,
            display_name: user.display_name,
            system_role,
            is_active: user.is_active,
            last_login_at: user.last_login_at,
            created_at: user.created_at,
        });
    }
    Ok(views)
}

fn parse_role(raw: &str) -> Result<SystemRole, UserError> {
    match raw {
        "super_admin" => Ok(SystemRole::SuperAdmin),
        "user" => Ok(SystemRole::User),
        _ => Err(UserError::Conflict("账号角色数据异常".to_owned())),
    }
}

/// 创建用户。`actor` 为 `None` 时表示 CLI 引导创建(仅用于首个超级管理员)。
pub async fn create_user(db: &DatabaseConnection, actor: Option<&CurrentUser>, payload: NewUser) -> Result<UserView, UserError> {
    if let Some(current_user) = actor {
        require_admin(current_user)?;
    }
    let account = normalize_account(&payload.account)?;
    let display_name = normalize_display_name(&payload.display_name)?;
    validate_password(&payload.password)?;
    let password_hash = hash_password(&payload.password).map_err(|_| UserError::InvalidInput("密码处理失败".to_owned()))?;
    let departments = load_active_departments(db, &payload.department_ids).await?;
    let department_names: Vec<&str> = departments.iter().map(|d| d.name.as_str()).collect();

    let now = Utc::now();
    let user_id = Uuid::now_v7();
    let txn = db.begin().await?;
    let user = users::ActiveModel {
        id: Set(user_id),
        account: Set(account.clone()),
        password_hash: Set(password_hash),
        display_name: Set(display_name.clone()),
        email: Set(None),
        system_role: Set(system_role_str(payload.system_role).to_owned()),
        user_type: Set(payload.user_type.clone()),
        is_active: Set(true),
        // 新账号(含 CLI 引导的首个超管)都用的是别人设置的初始密码,首登必须改密
        must_change_password: Set(true),
        last_login_at: Set(None),
        onboarded_at: Set(None),
        onboarding_state: Set(serde_json::json!({})),
        email_notify_enabled: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&txn)
    .await
    .map_err(map_unique_account)?;
    for department in &departments {
        user_departments::ActiveModel {
            user_id: Set(user_id),
            department_id: Set(department.id),
            joined_at: Set(now),
            revoked_at: Set(None),
        }
        .insert(&txn)
        .await?;
    }
    let dev = CurrentUser::dev_user();
    let actor_for_log: &CurrentUser = actor.unwrap_or(&dev);
    write_user_log(
        &txn,
        actor_for_log,
        user_id,
        "create",
        format!("创建用户 {account}"),
        json!({
            "account": account,
            "display_name": display_name,
            "system_role": system_role_str(payload.system_role),
            "departments": department_names,
        }),
        serde_json::to_value(&user).ok(),
    )
    .await?;
    txn.commit().await?;
    Ok(UserView {
        id: user.id,
        account: user.account,
        display_name: user.display_name,
        system_role: payload.system_role,
        is_active: user.is_active,
        last_login_at: user.last_login_at,
        created_at: user.created_at,
        departments: departments
            .into_iter()
            .map(|department| DepartmentBrief {
                id: department.id,
                name: department.name,
            })
            .collect(),
    })
}

pub async fn list_users(db: &DatabaseConnection, current_user: &CurrentUser, query: &ListUsersQuery) -> Result<UserListResponse, UserError> {
    require_admin(current_user)?;
    let (page, page_size) = query.normalized();
    let mut statement = users::Entity::find()
        .filter(users::Column::DeletedAt.is_null())
        .order_by_desc(users::Column::CreatedAt)
        .order_by_desc(users::Column::Id);
    if !query.include_inactive.unwrap_or(false) {
        statement = statement.filter(users::Column::IsActive.eq(true));
    }
    if let Some(search) = query.search.as_deref().map(str::trim).filter(|search| !search.is_empty()) {
        statement = statement.filter(Condition::any().add(users::Column::Account.contains(search)).add(users::Column::DisplayName.contains(search)));
    }
    if let Some(department_id) = query.department_id {
        let user_ids: Vec<Uuid> = user_departments::Entity::find()
            .filter(user_departments::Column::DepartmentId.eq(department_id))
            .filter(user_departments::Column::RevokedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|membership| membership.user_id)
            .collect();
        if user_ids.is_empty() {
            return Ok(UserListResponse {
                items: vec![],
                page,
                page_size,
                has_more: false,
                total: 0,
            });
        }
        statement = statement.filter(users::Column::Id.is_in(user_ids));
    }
    // ⚠️ 总数必须在 `.offset()`/`.limit()` **之前**算 —— 之后算出来的只是本页条数。
    //    `statement` 是 `Select`, 可直接 clone 出「同一套过滤条件、不分页」的计数查询。
    let total = statement.clone().count(db).await?;
    let mut models = statement.offset((page - 1) * page_size).limit(page_size + 1).all(db).await?;
    let has_more = models.len() > page_size as usize;
    models.truncate(page_size as usize);
    Ok(UserListResponse {
        items: attach_departments(db, models).await?,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 「可提及的人」—— 文档正文 `@人` 的候选池（docs/15 §9.7）。
///
/// ⚠️ 为什么不直接复用 `GET /departments/org-tree`：那个接口的成员是**从 `user_departments`
///    关联出来的**（`departments::service::org_tree`），**没分配部门的人天然不在里面**。
///    dev 库实测：21 个可用账号，org-tree 只覆盖 7 个 —— 包括 `admin` 在内的 14 个人 @不到。
///    这里按**用户表**取人，与部门归属无关。
///
/// ⚠️ 这是**任何登录用户**都能调的接口（见 `handlers::mentionable`，**不要**加 `require_admin`）：
///    普通成员写文档要 @同事，不能要求他是超管。
pub async fn list_mentionable_users(db: &DatabaseConnection) -> Result<MentionableListResponse, UserError> {
    let models = users::Entity::find()
        .filter(users::Column::DeletedAt.is_null())
        // 停用的账号 @了也没意义（点进去是个登不上的人），和前端原来的 `if (!m.is_active) continue` 同口径。
        .filter(users::Column::IsActive.eq(true))
        .order_by_asc(users::Column::DisplayName)
        .all(db)
        .await?;
    Ok(MentionableListResponse {
        items: models
            .into_iter()
            .map(|user| MentionableUser {
                id: user.id,
                display_name: user.display_name,
            })
            .collect(),
    })
}

/// 「按名字找人」—— 派活时查 UUID 用。任何**登录用户**都能调（不要求超管）。
///
/// 和 `list_users` 的分工：那边是用户管理（全量名录 + 系统角色 + 停用状态 + 部门筛选），
/// 只有超管能看；这边只回答「叫这个名字的人是谁」，所以只回 id / 姓名 / 账号，且只要登录。
pub async fn search_people(db: &DatabaseConnection, query: &SearchPeopleQuery) -> Result<PeopleListResponse, UserError> {
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).clamp(1, 50);
    let mut statement = users::Entity::find()
        .filter(users::Column::DeletedAt.is_null())
        .filter(users::Column::IsActive.eq(true))
        .order_by_asc(users::Column::DisplayName)
        .order_by_asc(users::Column::Id);
    if let Some(keyword) = query.keyword.as_deref().map(str::trim).filter(|keyword| !keyword.is_empty()) {
        statement = statement.filter(
            Condition::any()
                .add(users::Column::Account.contains(keyword))
                .add(users::Column::DisplayName.contains(keyword)),
        );
    }
    // ⚠️ 同 `list_users`：总数必须在 offset/limit 之前算，否则算到的只是本页条数。
    let total = statement.clone().count(db).await?;
    let mut models = statement.offset((page - 1) * page_size).limit(page_size + 1).all(db).await?;
    let has_more = models.len() > page_size as usize;
    models.truncate(page_size as usize);
    Ok(PeopleListResponse {
        items: models
            .into_iter()
            .map(|user| PeopleUser {
                id: user.id,
                display_name: user.display_name,
                account: user.account,
            })
            .collect(),
        page,
        page_size,
        has_more,
        total,
    })
}

pub async fn update_user(db: &DatabaseConnection, current_user: &CurrentUser, user_id: Uuid, request: UpdateUserRequest) -> Result<UserView, UserError> {
    require_admin(current_user)?;
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(UserError::NotFound)?;
    if request.is_active == Some(false) && user_id == current_user.user_id {
        return Err(UserError::Conflict("不能停用当前登录账号".to_owned()));
    }
    let mut diff = serde_json::Map::new();
    let password_changed = request.password.is_some();
    if let Some(password) = request.password.as_deref() {
        validate_password(password)?;
        diff.insert("password".to_owned(), json!("***"));
    }
    if let Some(display_name) = request.display_name.as_deref() {
        let display_name = normalize_display_name(display_name)?;
        diff.insert("display_name".to_owned(), json!(display_name));
    }
    if let Some(is_active) = request.is_active {
        diff.insert("is_active".to_owned(), json!(is_active));
    }
    let departments = match request.department_ids.as_deref() {
        Some(department_ids) => {
            let departments = load_active_departments(db, department_ids).await?;
            diff.insert("departments".to_owned(), json!(departments.iter().map(|d| d.name.clone()).collect::<Vec<_>>()));
            Some(departments)
        }
        None => None,
    };

    let now = Utc::now();
    let txn = db.begin().await?;
    let mut active: users::ActiveModel = user.clone().into();
    active.updated_at = Set(now);
    if let Some(display_name) = request.display_name {
        active.display_name = Set(normalize_display_name(&display_name)?);
    }
    if let Some(is_active) = request.is_active {
        active.is_active = Set(is_active);
    }
    if let Some(password) = request.password {
        let password_hash = hash_password(&password).map_err(|_| UserError::InvalidInput("密码处理失败".to_owned()))?;
        active.password_hash = Set(password_hash);
        // 管理员重置的密码同样是「别人设置的初始密码」,本人首登必须改密;
        // 旧会话已在下方随 refresh token 吊销失效,不会带着未改密标记继续续期。
        active.must_change_password = Set(true);
    }
    active.update(&txn).await.map_err(map_unique_account)?;

    // 改密或停用都立即吊销全部 refresh token:停用账号当场失去续期能力,
    // 仅剩手上的 access token 在其 TTL 内自然过期。
    if password_changed || request.is_active == Some(false) {
        // 单条 UPDATE 吊销该用户全部未吊销 token,替代逐条 update 的 N+1（仍在同事务内）。
        jwt_refresh_tokens::Entity::update_many()
            .filter(jwt_refresh_tokens::Column::UserId.eq(user_id))
            .filter(jwt_refresh_tokens::Column::RevokedAt.is_null())
            .col_expr(jwt_refresh_tokens::Column::RevokedAt, sea_orm::sea_query::Expr::value(Some(now)))
            .exec(&txn)
            .await?;
    }

    if let Some(departments) = departments {
        replace_memberships(&txn, user_id, departments, now).await?;
    }

    write_user_log(&txn, current_user, user_id, "update", format!("更新用户 {}", user.account), serde_json::Value::Object(diff), None).await?;
    txn.commit().await?;

    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(UserError::NotFound)?;
    Ok(attach_departments(db, vec![user]).await?.pop().expect("single user view"))
}

/// 软删除用户（`DELETE /users/{user_id}`，仅超级管理员）。
///
/// ⚠️ **只软删**：置 `deleted_at` / `deleted_by` / `delete_reason`，行**不物理删除** ——
///    任务、评论、文档、审计日志都按 uuid 引用用户，物理删了历史记录就成孤儿。
///    这三列与 `wikis` 同构；所有读路径（`list_users` / `list_mentionable_users` /
///    auth 的登录·刷新·`/me` / API Key 校验 `verify_api_key`）**本来就已经**带
///    `DeletedAt.is_null()`，所以软删即刻生效，不需要改别处。
///
/// ⚠️ **顺带置 `is_active = false`**：纯粹为了「防御 + 直查库时不误导」——
///    全仓还有几处 `users::Entity::find_by_id(...)` 故意**不过滤** `deleted_at`
///    （如任务指派人、评论作者，那里要的正是「让已删用户的名字仍然解析得出来」），
///    真出问题时至少 `is_active` 这层还兜着；也避免 `select account,is_active from users`
///    时一个已删账号显示成「在职」。
///
/// ⚠️ 两处**故意**的边界：
///    - **不能删自己**（与 `update_user` 的「不能停用当前登录账号」同口径），否则会把自己锁在外面；
///    - 删**别人**（含另一个超管）放行 —— 正因为不能删自己，操作者一定还在，系统里永远至少剩一个超管。
///
/// ⚠️ 生效范围要说清楚：refresh token 当场吊销、API Key 下次调用即失效（`verify_api_key` 回库校验）；
///    但**已经签发的 access token 在 TTL（默认 30 分钟）内仍然有效** ——
///    鉴权 extractor 只解 JWT 不回库（`http/extractors.rs`），这与「停用」是同一个已知窗口。
pub async fn delete_user(db: &DatabaseConnection, current_user: &CurrentUser, user_id: Uuid, reason: Option<String>) -> Result<(), UserError> {
    require_admin(current_user)?;
    let user = users::Entity::find_by_id(user_id)
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(UserError::NotFound)?;
    if user_id == current_user.user_id {
        return Err(UserError::Conflict("不能删除当前登录账号".to_owned()));
    }
    // 列是 `text`（无长度上限），但接口不该收无限长的入参 —— 与模块内其它字段同风格，超长直接拒。
    let reason = match reason.map(|raw| raw.trim().to_owned()).filter(|raw| !raw.is_empty()) {
        Some(raw) if raw.chars().count() > 200 => {
            return Err(UserError::InvalidInput("删除原因不超过 200 个字符".to_owned()));
        }
        other => other,
    };

    let now = Utc::now();
    let txn = db.begin().await?;
    let mut active: users::ActiveModel = user.clone().into();
    active.deleted_at = Set(Some(now));
    active.deleted_by = Set(Some(current_user.user_id));
    active.delete_reason = Set(reason.clone());
    active.is_active = Set(false);
    active.updated_at = Set(now);
    active.update(&txn).await?;

    // 与 update_user 同口径：refresh token 立即吊销（access token 只能等 TTL 自然过期）。
    let tokens = jwt_refresh_tokens::Entity::find()
        .filter(jwt_refresh_tokens::Column::UserId.eq(user_id))
        .filter(jwt_refresh_tokens::Column::RevokedAt.is_null())
        .all(&txn)
        .await?;
    for token in tokens {
        let mut token_active: jwt_refresh_tokens::ActiveModel = token.into();
        token_active.revoked_at = Set(Some(now));
        token_active.update(&txn).await?;
    }

    write_user_log(
        &txn,
        current_user,
        user_id,
        "delete",
        format!("删除用户 {}", user.account),
        json!({
            "account": user.account,
            "display_name": user.display_name,
            "system_role": user.system_role,
            "reason": reason,
        }),
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

async fn replace_memberships(txn: &sea_orm::DatabaseTransaction, user_id: Uuid, departments: Vec<departments::Model>, now: DateTime<Utc>) -> Result<(), UserError> {
    // (user_id, department_id) 是物理主键,已撤销的历史行仍占用该键,
    // 不能"先撤销再重插":保留交集、撤销多余行、复活重新加入的历史行,只插入全新行。
    let history = user_departments::Entity::find().filter(user_departments::Column::UserId.eq(user_id)).all(txn).await?;
    let target: HashSet<Uuid> = departments.iter().map(|d| d.id).collect();
    let mut existing: HashSet<Uuid> = HashSet::new();
    for membership in history {
        existing.insert(membership.department_id);
        let keep = target.contains(&membership.department_id);
        match (membership.revoked_at.is_some(), keep) {
            (false, true) | (true, false) => continue, // 归属不变 / 历史撤销行保持原样
            _ => {}
        }
        let mut active: user_departments::ActiveModel = membership.into();
        if keep {
            active.revoked_at = Set(None);
            active.joined_at = Set(now);
        } else {
            active.revoked_at = Set(Some(now));
        }
        active.update(txn).await?;
    }
    for department in departments {
        if existing.contains(&department.id) {
            continue;
        }
        user_departments::ActiveModel {
            user_id: Set(user_id),
            department_id: Set(department.id),
            joined_at: Set(now),
            revoked_at: Set(None),
        }
        .insert(txn)
        .await?;
    }
    Ok(())
}

pub async fn import_users(db: &DatabaseConnection, current_user: &CurrentUser, rows: Vec<(u64, ImportRow)>) -> Result<ImportReport, UserError> {
    require_admin(current_user)?;
    let department_index = load_department_index(db).await?;
    let mut report = ImportReport {
        total: rows.len() as u64,
        succeeded: 0,
        failed: 0,
        rows: vec![],
    };
    for (row_number, row) in rows {
        let account = row.account.trim().to_owned();
        let result = import_one(db, current_user, &department_index, row).await;
        let (success, message) = match result {
            Ok(()) => (true, "创建成功".to_owned()),
            Err(message) => (false, message),
        };
        if success {
            report.succeeded += 1;
        } else {
            report.failed += 1;
        }
        report.rows.push(ImportRowResult {
            row_number,
            account,
            success,
            message,
        });
    }
    Ok(report)
}

async fn import_one(db: &DatabaseConnection, current_user: &CurrentUser, department_index: &HashMap<String, departments::Model>, row: ImportRow) -> Result<(), String> {
    let mut department_ids = Vec::new();
    for name in row.department_names {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        match department_index.get(name) {
            Some(department) => department_ids.push(department.id),
            None => return Err(format!("部门不存在：{name}")),
        }
    }
    let result = create_user(
        db,
        Some(current_user),
        NewUser {
            account: row.account,
            password: row.password,
            display_name: row.display_name,
            system_role: SystemRole::User,
            user_type: "human".to_owned(),
            department_ids,
        },
    )
    .await;
    match result {
        Ok(_) => Ok(()),
        Err(UserError::Conflict(message)) | Err(UserError::InvalidInput(message)) => Err(message),
        Err(_) => Err("服务暂时不可用，请稍后重试".to_owned()),
    }
}

/// Excel 导入模板的示例行(账号 / 姓名 / 部门 / 初始密码)。
///
/// ⚠️ 抽成常量是为了让测试能直接断言它**合法**:2026-10-02 统一品牌名时,
/// 差点把示例密码换成「朴捷@2026」—— 那是 **7 个字符**,违反模板自己写的「8-128 位」
/// (`validate_password` 用的是 `chars().count()`,按**字符**不按字节)。
/// 示例行是发给管理员照着填的,写进去一个非法值比不写还糟。
const IMPORT_TEMPLATE_EXAMPLE: [&str; 4] = ["zhang.san", "张三", "研发部/平台组", "Pujie@2026"];

/// 生成 Excel 导入模板(表头 + 示例行 + 填写说明)。
pub fn build_import_template() -> Result<Vec<u8>, UserError> {
    use rust_xlsxwriter::{Format, Workbook};

    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet.set_name("员工导入").map_err(excel_error)?;
    let header_format = Format::new().set_bold();
    let headers = ["账号（必填）", "姓名（必填）", "部门（多选用 / 分隔，可留空）", "初始密码（必填，8-128 位）"];
    for (column, header) in headers.iter().enumerate() {
        worksheet.write_with_format(0, column as u16, *header, &header_format).map_err(excel_error)?;
    }
    for (column, value) in IMPORT_TEMPLATE_EXAMPLE.iter().enumerate() {
        worksheet.write(1, column as u16, *value).map_err(excel_error)?;
    }
    let widths = [18.0, 16.0, 30.0, 24.0];
    for (column, width) in widths.iter().enumerate() {
        worksheet.set_column_width(column as u16, *width).map_err(excel_error)?;
    }

    let notes = workbook.add_worksheet();
    notes.set_name("填写说明").map_err(excel_error)?;
    let note_lines = [
        "1. 第一行为表头，请勿修改列名与顺序；从第二行开始每行一个员工。",
        "2. 账号：登录用唯一标识，2-64 个字符；已存在的账号该行会失败，其余行不受影响。",
        "3. 部门：填写系统中已存在的部门名称，多个部门用 / 分隔；留空表示暂不归属部门。",
        "4. 初始密码：8-128 个字符，员工登录后可在个人设置中修改。",
        "5. 部门不匹配的行会标记失败并说明原因，不会自动创建新部门。",
    ];
    for (row, line) in note_lines.iter().enumerate() {
        notes.write(row as u32, 0, *line).map_err(excel_error)?;
    }
    notes.set_column_width(0, 80.0).map_err(excel_error)?;

    workbook.save_to_buffer().map_err(|error| UserError::Excel(format!("模板生成失败：{error}")))
}

fn excel_error(error: rust_xlsxwriter::XlsxError) -> UserError {
    UserError::Excel(format!("模板生成失败：{error}"))
}

/// 解析导入的 Excel，返回 (行号, 行数据)；行号从 2 开始(第一行为表头)。
pub fn parse_import_workbook(bytes: &[u8]) -> Result<Vec<(u64, ImportRow)>, UserError> {
    use calamine::{Reader, open_workbook_auto_from_rs};
    use std::io::Cursor;

    let cursor = Cursor::new(bytes.to_vec());
    let mut workbook = open_workbook_auto_from_rs(cursor).map_err(|error| UserError::Excel(format!("文件无法解析：{error}")))?;
    let range = match workbook.worksheet_range_at(0) {
        Some(result) => result.map_err(|error| UserError::Excel(format!("工作表读取失败：{error}")))?,
        None => return Err(UserError::Excel("Excel 中没有工作表".to_owned())),
    };
    let mut rows = range.rows();
    let header = rows.next().ok_or(UserError::Excel("Excel 内容为空".to_owned()))?;
    let column_of = |keyword: &str| -> Option<usize> { header.iter().position(|cell| cell_string(cell).contains(keyword)) };
    let account_column = column_of("账号").ok_or_else(|| UserError::InvalidInput("模板缺少「账号」列".to_owned()))?;
    let name_column = column_of("姓名").ok_or_else(|| UserError::InvalidInput("模板缺少「姓名」列".to_owned()))?;
    let department_column = column_of("部门");
    let password_column = column_of("密码").ok_or_else(|| UserError::InvalidInput("模板缺少「初始密码」列".to_owned()))?;

    let mut parsed = Vec::new();
    for (index, row) in rows.enumerate() {
        let row_number = (index + 2) as u64;
        let cell = |column: usize| row.get(column).map(cell_string).unwrap_or_default();
        let account = cell(account_column);
        let display_name = cell(name_column);
        let password = cell(password_column);
        let department_names = department_column
            .map(|column| cell(column).split('/').map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()).collect::<Vec<_>>())
            .unwrap_or_default();
        if account.trim().is_empty() && display_name.trim().is_empty() && password.trim().is_empty() {
            continue;
        }
        parsed.push((
            row_number,
            ImportRow {
                account,
                display_name,
                department_names,
                password,
            },
        ));
    }
    Ok(parsed)
}

fn cell_string(cell: &calamine::Data) -> String {
    use calamine::Data;
    match cell {
        Data::Empty => String::new(),
        Data::String(value) => value.trim().to_owned(),
        Data::Float(value) => {
            if value.fract() == 0.0 {
                format!("{}", *value as i64)
            } else {
                value.to_string()
            }
        }
        Data::Int(value) => value.to_string(),
        Data::Bool(value) => value.to_string(),
        other => other.to_string().trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::IMPORT_TEMPLATE_EXAMPLE;

    /// 模板示例行里的初始密码必须满足**模板自己写的规则**(8-128 个字符)。
    ///
    /// 2026-10-02 统一品牌名时差点把 `Projecty@2026` 换成「朴捷@2026」——
    /// 后者只有 7 个字符,会把示例行改成一个**非法值**,而这份模板是发给管理员照着填的。
    /// 换个品牌名不该悄悄改坏示例,所以把这条钉成测试。
    #[test]
    fn import_template_example_password_passes_its_own_rule() {
        let password = IMPORT_TEMPLATE_EXAMPLE[3];
        let length = password.chars().count();
        assert!((8..=128).contains(&length), "示例密码 {password:?} 长度 {length} 不在 8-128,违反模板表头自己写的规则");
    }

    /// 示例行的账号也得过账号规则(2-64 个字符),免得表头和示例自相矛盾。
    #[test]
    fn import_template_example_account_is_valid() {
        let account = IMPORT_TEMPLATE_EXAMPLE[0];
        let length = account.chars().count();
        assert!((2..=64).contains(&length), "示例账号 {account:?} 长度 {length} 不在 2-64");
    }
}
