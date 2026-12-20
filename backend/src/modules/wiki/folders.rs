//! Wiki 文档目录(wiki_folders):列表 / 新建 / 改名 / 删除。
//!
//! 目录是**纯容器**,扁平一层不嵌套。权限口径与文档一致(见 `service::check_permission`)。
//!
//! 2026-10-08 起目录**本身可以被授权**(`wiki_folder_grants`),目录下的文档**继承**它:
//!   - global     个人目录,创建者 + 被授权者可见(列表要一并列出来,见 `granted_folder_ids`)
//!   - department 部门目录,本部门成员可写、祖先部门成员可读、兄弟部门不可见,外加被授权者
//!   - project    项目目录,按 authz 解析出的有效项目角色定读写
//!
//! ⚠️ 项目目录**不支持**目录授权 —— 与「项目文档不支持文档级授权」同一条纪律:
//!    项目权限由项目成员决定,不另开例外通道。见 `require_folder_grant_manager`。
//! ⚠️ 目录授权只管**目录里的文档**,**不**赋予改目录本身(改名 / 删除)的权力:
//!    `ensure_perm` 刻意不读 `wiki_folder_grants`。
//!
//! ⚠️ 删除目录**不删文档**:只把 `wikis.folder_id` 置 NULL,文档回到「未分类」
//! (迁移 m20260922_000039_wiki_folders 的注释里就是这么定的)。

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::{DateTime, Utc};
use projecty_entity::{department_closure, departments, user_departments, users, wiki_folder_grants, wiki_folders, wikis};
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::application::authz;
use crate::http::{
    error::{ApiEnvelope, AppError, success},
    extractors::CurrentUser,
};
use crate::state::AppState;

use super::service::WikiError;

/// 与 wiki_folders.name VARCHAR(255) 对齐
const FOLDER_NAME_MAX: usize = 255;

#[derive(Debug, Clone, Serialize)]
pub struct WikiFolderView {
    pub id: Uuid,
    pub name: String,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// 目录下未删除的文档数(侧栏徽章用)
    pub doc_count: i64,
}

// ---------- 权限 ----------

#[derive(Clone, Copy)]
enum FolderPerm {
    Read,
    Write,
}

fn scope_ok(scope: &str) -> bool {
    matches!(scope, "global" | "department" | "project")
}

/// 我所在部门 + 其所有子孙部门(closure 含自身)。这些部门的目录我至少可读。
async fn readable_dept_ids(db: &DatabaseConnection, user_id: Uuid) -> Result<Vec<Uuid>, WikiError> {
    let mine: Vec<Uuid> = user_departments::Entity::find()
        .filter(user_departments::Column::UserId.eq(user_id))
        .filter(user_departments::Column::RevokedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.department_id)
        .collect();
    if mine.is_empty() {
        return Ok(Vec::new());
    }
    Ok(department_closure::Entity::find()
        .filter(department_closure::Column::AncestorId.is_in(mine))
        .all(db)
        .await?
        .into_iter()
        .map(|c| c.descendant_id)
        .collect())
}

/// 非创建者时按 scope 判权限;创建者与超管的旁路在 `ensure_perm` 里。
async fn scope_allows(db: &DatabaseConnection, current_user: &CurrentUser, scope: &str, scope_id: Option<Uuid>, required: FolderPerm) -> Result<bool, WikiError> {
    match scope {
        // 个人目录没有结构性权限,只有创建者(已在上层判过)
        "global" => Ok(false),
        "department" => {
            let Some(dept_id) = scope_id else { return Ok(false) };
            let readable = readable_dept_ids(db, current_user.user_id).await?;
            let is_my_dept = user_departments::Entity::find()
                .filter(user_departments::Column::UserId.eq(current_user.user_id))
                .filter(user_departments::Column::DepartmentId.eq(dept_id))
                .filter(user_departments::Column::RevokedAt.is_null())
                .one(db)
                .await?
                .is_some();
            if is_my_dept {
                return Ok(true); // 本部门成员:可读可写
            }
            if matches!(required, FolderPerm::Write) {
                return Ok(false);
            }
            Ok(readable.contains(&dept_id)) // 祖先部门成员:只读
        }
        "project" => {
            let Some(project_id) = scope_id else { return Ok(false) };
            // 超管旁路：与 department 分支（下面 list_folders 179 行）同一纪律——
            // 超管若不在项目成员里，resolve_effective_project_role 返回的是 User 角色
            //（内部固定传 SystemRole::User，不返回 SuperAdmin），会误判成无权。
            if current_user.system_role.is_super_admin() {
                return Ok(true);
            }
            let role = authz::resolve_effective_project_role(db, current_user.user_id, project_id).await?;
            Ok(match required {
                FolderPerm::Read => role.can_read_project(),
                FolderPerm::Write => role.can_create_task(),
            })
        }
        _ => Ok(false),
    }
}

async fn ensure_perm(db: &DatabaseConnection, current_user: &CurrentUser, folder: &wiki_folders::Model, required: FolderPerm) -> Result<(), WikiError> {
    // 内置目录(产品使用手册)对任何人不可改 —— 与 `service::is_builtin_readonly` 同一套纪律:
    // **先于一切身份判定**(创建者与超管也不例外,而播种者恰恰就是创建者)。
    // 不堵的话:改名会让 `manual::ensure_folder` 的**按名字认领**失效(下次启动新建一个同名目录、
    // 旧的留成空目录);删除会把 11 篇的 `folder_id` 置 null。两者都要等重启才自愈。
    if matches!(required, FolderPerm::Write) && super::manual::is_builtin_folder(db, folder.id).await? {
        return Err(WikiError::Forbidden);
    }
    if current_user.system_role.is_super_admin() || folder.created_by == current_user.user_id {
        return Ok(());
    }
    if scope_allows(db, current_user, &folder.scope, folder.scope_id, required).await? {
        return Ok(());
    }
    Err(WikiError::Forbidden)
}

// ---------- 查询 ----------

/// `GET /wiki/folders?scope=…&scope_id=…`
///
/// 前端侧栏一次拉 `scope=department`(不带 scope_id)再按 `scope_id` 客户端分组,
/// 所以这里不指定 scope_id 时必须回「我**可读**的全部部门目录」,不能全表返回。
pub async fn list_folders(db: &DatabaseConnection, current_user: &CurrentUser, scope: &str, scope_id: Option<Uuid>) -> Result<Vec<WikiFolderView>, WikiError> {
    if !scope_ok(scope) {
        return Err(WikiError::InvalidInput(format!("不支持的 scope: {scope}")));
    }
    let mut q = wiki_folders::Entity::find().filter(wiki_folders::Column::Scope.eq(scope));
    match scope {
        "global" => {
            // 个人目录是「我的」不是「大家的」:即便超管也不列别人的。
            //
            // ⚠️ 例外:装着内置文档的目录(产品使用手册)要列给所有人。它由二进制播种、
            //    属主是第一个超管,若只按 created_by 过滤,别的账号既看不到这个目录节点,
            //    前端侧栏又会把它下面的文档**静默丢掉** —— WikiTreeNav 按 folder_id 分组,
            //    没有对应目录节点的文档根本渲染不出来(见 manual.rs::MANUAL_FOLDER_NAME)。
            let builtin_folders = super::manual::builtin_folder_ids(db).await?;
            // ⚠️ 被授权给我的目录**必须**一并返回。前端 `WikiTreeNav` 是按 folder_id 分组的:
            //    目录节点不在 `folders` 列表里,它下面的文档就被**静默丢掉** ——
            //    表现出来就是「授权了,但他什么都看不到」。
            let granted_folders = granted_folder_ids(db, current_user.user_id).await?;
            let mut cond = Condition::any().add(wiki_folders::Column::CreatedBy.eq(current_user.user_id));
            if !builtin_folders.is_empty() {
                cond = cond.add(wiki_folders::Column::Id.is_in(builtin_folders));
            }
            if !granted_folders.is_empty() {
                cond = cond.add(wiki_folders::Column::Id.is_in(granted_folders));
            }
            q = q.filter(cond);
        }
        "department" => {
            // 超管不受部门边界限制 —— 与 `ensure_perm`(能改任意部门的目录)、`create_folder`
            // (能在任意部门建目录)的旁路同一套纪律。**这条以前漏了**,后果很隐蔽:
            // 超管能改、能建,却在侧栏**看不到**这些目录;而前端 `WikiTreeNav` 是按 `folder_id`
            // 分组的 ⇒ 目录里的文档会被**静默丢掉**(不报错,只是不显示)。
            if current_user.system_role.is_super_admin() {
                if let Some(id) = scope_id {
                    q = q.filter(wiki_folders::Column::ScopeId.eq(id));
                }
            } else {
                // 与 global 同理:被授权给我的目录要一并返回,否则它下面的文档会在侧栏静默消失。
                let granted_folders = granted_folder_ids(db, current_user.user_id).await?;
                if let Some(id) = scope_id {
                    if scope_allows(db, current_user, scope, Some(id), FolderPerm::Read).await? {
                        q = q.filter(wiki_folders::Column::ScopeId.eq(id));
                    } else if granted_folders.is_empty() {
                        return Err(WikiError::Forbidden);
                    } else {
                        // 这个部门我读不到,但其中**有我被授权的目录** —— 跨部门共享正是目录授权
                        // 的主要用途,不能因为「这个部门整体不可读」就把它们全挡掉。
                        q = q.filter(Condition::all().add(wiki_folders::Column::ScopeId.eq(id)).add(wiki_folders::Column::Id.is_in(granted_folders)));
                    }
                } else {
                    let readable = readable_dept_ids(db, current_user.user_id).await?;
                    if readable.is_empty() && granted_folders.is_empty() {
                        return Ok(Vec::new());
                    }
                    let mut cond = Condition::any();
                    if !readable.is_empty() {
                        cond = cond.add(wiki_folders::Column::ScopeId.is_in(readable));
                    }
                    if !granted_folders.is_empty() {
                        cond = cond.add(wiki_folders::Column::Id.is_in(granted_folders));
                    }
                    q = q.filter(cond);
                }
            }
        }
        _ => {
            // project:必须指定项目,否则无从判断可见范围
            let Some(id) = scope_id else {
                return Err(WikiError::InvalidInput("项目目录必须提供 scope_id".into()));
            };
            if !scope_allows(db, current_user, scope, Some(id), FolderPerm::Read).await? {
                return Err(WikiError::Forbidden);
            }
            q = q.filter(wiki_folders::Column::ScopeId.eq(id));
        }
    }

    let rows = q.order_by_asc(wiki_folders::Column::CreatedAt).all(db).await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = rows.iter().map(|f| f.id).collect();
    let docs = wikis::Entity::find()
        .filter(wikis::Column::DeletedAt.is_null())
        .filter(wikis::Column::FolderId.is_in(ids))
        .all(db)
        .await?;
    let mut counts: HashMap<Uuid, i64> = HashMap::new();
    for d in docs {
        if let Some(fid) = d.folder_id {
            *counts.entry(fid).or_insert(0) += 1;
        }
    }
    Ok(rows
        .into_iter()
        .map(|f| {
            let n = counts.get(&f.id).copied().unwrap_or(0);
            to_folder_view(f, n)
        })
        .collect())
}

// ---------- 新建 ----------

#[derive(Debug, Deserialize)]
pub struct CreateFolderInput {
    pub name: String,
    pub scope: String,
    pub scope_id: Option<Uuid>,
}

pub async fn create_folder(db: &DatabaseConnection, current_user: &CurrentUser, input: CreateFolderInput) -> Result<WikiFolderView, WikiError> {
    let name = validate_name(&input.name)?;
    if !scope_ok(&input.scope) {
        return Err(WikiError::InvalidInput(format!("不支持的 scope: {}", input.scope)));
    }

    let scope_id = match input.scope.as_str() {
        "global" => None,
        "department" => {
            let dept_id = input.scope_id.ok_or_else(|| WikiError::InvalidInput("部门目录必须提供 scope_id".into()))?;
            // 与文档同口径:只能建到自己**直接所属**的部门
            if !current_user.system_role.is_super_admin() {
                let membership = user_departments::Entity::find()
                    .filter(user_departments::Column::UserId.eq(current_user.user_id))
                    .filter(user_departments::Column::DepartmentId.eq(dept_id))
                    .filter(user_departments::Column::RevokedAt.is_null())
                    .one(db)
                    .await?;
                if membership.is_none() {
                    return Err(WikiError::InvalidInput("只能在自己所属的部门下建目录".into()));
                }
            }
            Some(dept_id)
        }
        "project" => {
            let project_id = input.scope_id.ok_or_else(|| WikiError::InvalidInput("项目目录必须提供 scope_id".into()))?;
            if !current_user.system_role.is_super_admin() {
                let role = authz::resolve_effective_project_role(db, current_user.user_id, project_id).await?;
                if !role.can_create_task() {
                    return Err(WikiError::Forbidden);
                }
            }
            Some(project_id)
        }
        _ => unreachable!("scope 已由 scope_ok 校验"),
    };

    if duplicate_name(db, &input.scope, scope_id, &name, current_user.user_id, None).await?.is_some() {
        return Err(WikiError::InvalidInput("同名目录已存在".into()));
    }

    let now = Utc::now();
    let folder = wiki_folders::ActiveModel {
        id: Set(Uuid::now_v7()),
        name: Set(name),
        scope: Set(input.scope),
        scope_id: Set(scope_id),
        created_by: Set(current_user.user_id),
        created_at: Set(now),
        updated_at: Set(now),
    };
    let inserted = folder.insert(db).await?;
    Ok(to_folder_view(inserted, 0))
}

// ---------- 改名 / 删除 ----------

#[derive(Debug, Deserialize)]
pub struct RenameFolderInput {
    pub name: String,
}

pub async fn rename_folder(db: &DatabaseConnection, current_user: &CurrentUser, folder_id: Uuid, input: RenameFolderInput) -> Result<WikiFolderView, WikiError> {
    let name = validate_name(&input.name)?;
    let folder = wiki_folders::Entity::find_by_id(folder_id).one(db).await?.ok_or(WikiError::NotFound)?;
    ensure_perm(db, current_user, &folder, FolderPerm::Write).await?;

    if duplicate_name(db, &folder.scope, folder.scope_id, &name, folder.created_by, Some(folder_id)).await?.is_some() {
        return Err(WikiError::InvalidInput("同名目录已存在".into()));
    }

    let mut active: wiki_folders::ActiveModel = folder.clone().into();
    active.name = Set(name);
    active.updated_at = Set(Utc::now());
    let updated = active.update(db).await?;
    let doc_count = count_docs(db, folder_id).await?;
    Ok(to_folder_view(updated, doc_count))
}

pub async fn delete_folder(db: &DatabaseConnection, current_user: &CurrentUser, folder_id: Uuid) -> Result<(), WikiError> {
    let folder = wiki_folders::Entity::find_by_id(folder_id).one(db).await?.ok_or(WikiError::NotFound)?;
    ensure_perm(db, current_user, &folder, FolderPerm::Write).await?;

    let txn = db.begin().await?;
    // 目录是纯容器:先把里面的文档摘出来(回到「未分类」),再删目录本身。
    // 不过滤 deleted_at —— 软删的文档也一起摘,免得留下指向已删目录的悬空 folder_id。
    // 单条 UPDATE 把目录内所有文档的 folder_id 置空,替代逐条 update 的 N+1（含软删文档）。
    // 仍在 delete_folder 的事务内,与删目录原子提交。
    wikis::Entity::update_many()
        .filter(wikis::Column::FolderId.eq(folder_id))
        .col_expr(wikis::Column::FolderId, sea_orm::sea_query::Expr::value(Option::<Uuid>::None))
        .exec(&txn)
        .await?;
    wiki_folders::Entity::delete_by_id(folder_id).exec(&txn).await?;
    txn.commit().await?;
    Ok(())
}

/// 我**看得见**的目录(经目录授权):直接授权给我的,以及授权给我所在部门(或其祖先)的。
///
/// ⚠️ 部门那一路不能漏。目录授权给某部门之后,那个部门的人**看不到目录节点**的话,
///    它下面的文档会被侧栏的 `groupByFolder` 静默丢掉 —— 表现是「授权了但没生效」。
async fn granted_folder_ids(db: &DatabaseConnection, user_id: Uuid) -> Result<Vec<Uuid>, WikiError> {
    let mut out: Vec<Uuid> = wiki_folder_grants::Entity::find()
        .filter(wiki_folder_grants::Column::GranteeType.eq("user"))
        .filter(wiki_folder_grants::Column::GranteeId.eq(user_id))
        .filter(wiki_folder_grants::Column::RevokedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|g| g.folder_id)
        .collect();
    let ancestor_ids = dept_ancestor_ids(db, user_id).await?;
    if !ancestor_ids.is_empty() {
        out.extend(
            wiki_folder_grants::Entity::find()
                .filter(wiki_folder_grants::Column::GranteeType.eq("department"))
                .filter(wiki_folder_grants::Column::GranteeId.is_in(ancestor_ids))
                .filter(wiki_folder_grants::Column::RevokedAt.is_null())
                .all(db)
                .await?
                .into_iter()
                .map(|g| g.folder_id),
        );
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// 我所在部门 + 其全部祖先(closure 含自身 depth=0)。
/// 与 `readable_dept_ids` 方向相反:那个是「子孙」(向下可见),这个是「祖先」(向上继承授权)。
async fn dept_ancestor_ids(db: &DatabaseConnection, user_id: Uuid) -> Result<Vec<Uuid>, WikiError> {
    let mine: Vec<Uuid> = user_departments::Entity::find()
        .filter(user_departments::Column::UserId.eq(user_id))
        .filter(user_departments::Column::RevokedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.department_id)
        .collect();
    if mine.is_empty() {
        return Ok(Vec::new());
    }
    Ok(department_closure::Entity::find()
        .filter(department_closure::Column::DescendantId.is_in(mine))
        .all(db)
        .await?
        .into_iter()
        .map(|c| c.ancestor_id)
        .collect())
}

// ---------- 目录级授权 ----------

#[derive(Debug, Clone, Serialize)]
pub struct FolderGrantView {
    pub id: Uuid,
    pub folder_id: Uuid,
    pub grantee_type: String,
    pub grantee_id: Uuid,
    pub grantee_name: String,
    pub perm: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct AddFolderGrantInput {
    /// user | department
    pub grantee_type: String,
    /// grantee_type=user 时按登录账号解析用户
    pub account: Option<String>,
    /// grantee_type=department 时的部门 id
    pub department_id: Option<Uuid>,
    /// read | write
    pub perm: String,
}

/// 谁能管这个目录的授权:目录创建者或超管。
///
/// ⚠️ 判据比「能改目录」**更严**:本部门成员对部门目录有 Write(能改名),但不该因此
///    就能把目录共享给别的部门 —— 授权是权限变更,收口到创建者(超管除外)。
/// ⚠️ 内置手册目录对任何人不可授权 —— 与 `ensure_perm` 的只读纪律同一条,
///    同样写在身份判定**之前**(播种者恰恰就是创建者)。
/// ⚠️ 项目目录不支持目录授权 —— 与「项目文档不支持文档级授权」同一条纪律。
async fn require_folder_grant_manager(db: &DatabaseConnection, current_user: &CurrentUser, folder_id: Uuid) -> Result<wiki_folders::Model, WikiError> {
    let folder = wiki_folders::Entity::find_by_id(folder_id).one(db).await?.ok_or(WikiError::NotFound)?;
    if super::manual::is_builtin_folder(db, folder_id).await? {
        return Err(WikiError::Forbidden);
    }
    if folder.created_by != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(WikiError::Forbidden);
    }
    if folder.scope == "project" {
        return Err(WikiError::InvalidInput("项目目录的权限由项目成员决定,不支持目录授权".into()));
    }
    Ok(folder)
}

async fn grantee_name(db: &DatabaseConnection, grantee_type: &str, grantee_id: Uuid) -> Result<String, WikiError> {
    if grantee_type == "user" {
        let u = users::Entity::find_by_id(grantee_id).one(db).await?;
        return Ok(u.map(|u| format!("{} ({})", u.display_name, u.account)).unwrap_or_else(|| "已删除用户".into()));
    }
    let d = departments::Entity::find_by_id(grantee_id).one(db).await?;
    Ok(d.map(|d| d.name).unwrap_or_else(|| "已删除部门".into()))
}

pub async fn list_folder_grants(db: &DatabaseConnection, current_user: &CurrentUser, folder_id: Uuid) -> Result<Vec<FolderGrantView>, WikiError> {
    require_folder_grant_manager(db, current_user, folder_id).await?;
    let rows = wiki_folder_grants::Entity::find()
        .filter(wiki_folder_grants::Column::FolderId.eq(folder_id))
        .filter(wiki_folder_grants::Column::RevokedAt.is_null())
        .order_by_asc(wiki_folder_grants::Column::CreatedAt)
        .all(db)
        .await?;
    // 被授权人一次性批量取名,消除逐条 grantee_name 的 N+1。
    let grantees: Vec<(String, Uuid)> = rows.iter().map(|g| (g.grantee_type.clone(), g.grantee_id)).collect();
    let names = super::service::grantee_names(db, &grantees).await?;
    let mut out = Vec::with_capacity(rows.len());
    for g in rows {
        out.push(FolderGrantView {
            id: g.id,
            folder_id: g.folder_id,
            grantee_type: g.grantee_type.clone(),
            grantee_id: g.grantee_id,
            grantee_name: super::service::grantee_name_or(&names, &g.grantee_type, g.grantee_id),
            perm: g.perm,
            created_at: g.created_at,
        });
    }
    Ok(out)
}

/// 新增目录授权;同一 (目录, 受权对象) 已有活跃授权时原地更新 perm(upsert)。
///
/// 与文档授权同一条纪律:授权变更与审计日志**同事务**,日志写不进则授权不落库。
pub async fn add_folder_grant(db: &DatabaseConnection, current_user: &CurrentUser, folder_id: Uuid, input: AddFolderGrantInput) -> Result<FolderGrantView, WikiError> {
    let folder = require_folder_grant_manager(db, current_user, folder_id).await?;
    if input.perm != "read" && input.perm != "write" {
        return Err(WikiError::InvalidInput("perm 仅支持 read/write".into()));
    }
    let (grantee_type, grantee_id) = match input.grantee_type.as_str() {
        "user" => {
            let account = input
                .account
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| WikiError::InvalidInput("grantee_type=user 时缺少 account".into()))?;
            let u = users::Entity::find()
                .filter(users::Column::Account.eq(account))
                .filter(users::Column::DeletedAt.is_null())
                .one(db)
                .await?
                .ok_or_else(|| WikiError::InvalidInput(format!("用户不存在: {account}")))?;
            if u.id == folder.created_by {
                return Err(WikiError::InvalidInput("目录创建者已拥有全部权限,无需授权".into()));
            }
            ("user".to_owned(), u.id)
        }
        "department" => {
            let dept_id = input.department_id.ok_or_else(|| WikiError::InvalidInput("grantee_type=department 时缺少 department_id".into()))?;
            departments::Entity::find_by_id(dept_id)
                .filter(departments::Column::DeletedAt.is_null())
                .one(db)
                .await?
                .ok_or_else(|| WikiError::InvalidInput("部门不存在".into()))?;
            ("department".to_owned(), dept_id)
        }
        other => return Err(WikiError::InvalidInput(format!("不支持的 grantee_type: {other}"))),
    };

    let existing = wiki_folder_grants::Entity::find()
        .filter(wiki_folder_grants::Column::FolderId.eq(folder_id))
        .filter(wiki_folder_grants::Column::GranteeType.eq(&grantee_type))
        .filter(wiki_folder_grants::Column::GranteeId.eq(grantee_id))
        .filter(wiki_folder_grants::Column::RevokedAt.is_null())
        .one(db)
        .await?;
    // 显示名在事务外算好(grantee_name 只接受 &DatabaseConnection)
    let display_name = grantee_name(db, &grantee_type, grantee_id).await?;
    let old_perm = existing.as_ref().map(|g| g.perm.clone());

    let txn = db.begin().await?;
    let model = if let Some(g) = existing {
        let mut active: wiki_folder_grants::ActiveModel = g.into();
        active.perm = Set(input.perm.clone());
        active.update(&txn).await?
    } else {
        wiki_folder_grants::ActiveModel {
            id: Set(Uuid::now_v7()),
            folder_id: Set(folder_id),
            grantee_type: Set(grantee_type.clone()),
            grantee_id: Set(grantee_id),
            perm: Set(input.perm.clone()),
            created_by: Set(current_user.user_id),
            created_at: Set(Utc::now()),
            revoked_at: Set(None),
        }
        .insert(&txn)
        .await?
    };
    let (action, summary) = match &old_perm {
        Some(old) => ("grant_updated", format!("更新目录《{}》对 {} 的授权：{} → {}", folder.name, display_name, old, model.perm)),
        None => ("grant_created", format!("新增目录《{}》对 {} 的 {} 授权", folder.name, display_name, model.perm)),
    };
    super::service::write_folder_op_log(
        &txn,
        current_user,
        action,
        Some(model.id),
        summary,
        serde_json::json!({
            "folder_id": folder_id,
            "grantee_type": model.grantee_type.clone(),
            "grantee_id": model.grantee_id,
            "grantee_name": display_name.clone(),
            "perm": model.perm.clone(),
            "old_perm": old_perm,
        }),
    )
    .await?;
    txn.commit().await?;
    Ok(FolderGrantView {
        id: model.id,
        folder_id: model.folder_id,
        grantee_type: model.grantee_type,
        grantee_id: model.grantee_id,
        grantee_name: display_name,
        perm: model.perm,
        created_at: model.created_at,
    })
}

pub async fn revoke_folder_grant(db: &DatabaseConnection, current_user: &CurrentUser, folder_id: Uuid, grant_id: Uuid) -> Result<(), WikiError> {
    let folder = require_folder_grant_manager(db, current_user, folder_id).await?;
    let grant = wiki_folder_grants::Entity::find_by_id(grant_id)
        .filter(wiki_folder_grants::Column::FolderId.eq(folder_id))
        .filter(wiki_folder_grants::Column::RevokedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::GrantNotFound)?;
    let display_name = grantee_name(db, &grant.grantee_type, grant.grantee_id).await?;
    let diff = serde_json::json!({
        "folder_id": folder_id,
        "grantee_type": grant.grantee_type.clone(),
        "grantee_id": grant.grantee_id,
        "grantee_name": display_name.clone(),
        "perm": grant.perm.clone(),
    });
    let txn = db.begin().await?;
    let mut active: wiki_folder_grants::ActiveModel = grant.into();
    active.revoked_at = Set(Some(Utc::now()));
    active.update(&txn).await?;
    super::service::write_folder_op_log(
        &txn,
        current_user,
        "grant_revoked",
        Some(grant_id),
        format!("吊销目录《{}》对 {} 的授权", folder.name, display_name),
        diff,
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

// ---------- HTTP handlers ----------

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub scope: Option<String>,
    pub scope_id: Option<Uuid>,
}

pub async fn list(State(state): State<AppState>, current_user: CurrentUser, Query(q): Query<ListQuery>) -> Result<Json<ApiEnvelope<Vec<WikiFolderView>>>, AppError> {
    let scope = q.scope.unwrap_or_else(|| "global".to_owned());
    let rows = list_folders(&state.db, &current_user, &scope, q.scope_id).await.map_err(map_err)?;
    Ok(success(rows))
}

pub async fn create(State(state): State<AppState>, current_user: CurrentUser, Json(input): Json<CreateFolderInput>) -> Result<Json<ApiEnvelope<WikiFolderView>>, AppError> {
    let view = create_folder(&state.db, &current_user, input).await.map_err(map_err)?;
    Ok(success(view))
}

pub async fn rename(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(folder_id): Path<Uuid>,
    Json(input): Json<RenameFolderInput>,
) -> Result<Json<ApiEnvelope<WikiFolderView>>, AppError> {
    let view = rename_folder(&state.db, &current_user, folder_id, input).await.map_err(map_err)?;
    Ok(success(view))
}

pub async fn delete(State(state): State<AppState>, current_user: CurrentUser, Path(folder_id): Path<Uuid>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    delete_folder(&state.db, &current_user, folder_id).await.map_err(map_err)?;
    Ok(success(()))
}

pub async fn list_grants(State(state): State<AppState>, current_user: CurrentUser, Path(folder_id): Path<Uuid>) -> Result<Json<ApiEnvelope<Vec<FolderGrantView>>>, AppError> {
    let rows = list_folder_grants(&state.db, &current_user, folder_id).await.map_err(map_err)?;
    Ok(success(rows))
}

pub async fn add_grant(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(folder_id): Path<Uuid>,
    Json(input): Json<AddFolderGrantInput>,
) -> Result<Json<ApiEnvelope<FolderGrantView>>, AppError> {
    let view = add_folder_grant(&state.db, &current_user, folder_id, input).await.map_err(map_err)?;
    // 目录授权是**被里面的文档继承**的,生效对象是文档不是目录 ——
    // 只重校验目录本身等于没校验。见 `collab::recheck_folder`。
    state.wiki_registry.recheck_folder(&state.db, folder_id).await;
    Ok(success(view))
}

pub async fn revoke_grant(State(state): State<AppState>, current_user: CurrentUser, Path((folder_id, grant_id)): Path<(Uuid, Uuid)>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    revoke_folder_grant(&state.db, &current_user, folder_id, grant_id).await.map_err(map_err)?;
    state.wiki_registry.recheck_folder(&state.db, folder_id).await;
    Ok(success(()))
}

// ---------- 工具 ----------

fn validate_name(raw: &str) -> Result<String, WikiError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(WikiError::InvalidInput("目录名不能为空".into()));
    }
    if name.chars().count() > FOLDER_NAME_MAX {
        return Err(WikiError::InvalidInput(format!("目录名不能超过 {FOLDER_NAME_MAX} 个字符")));
    }
    Ok(name.to_owned())
}

/// 查同 scope 下的重名目录。
///
/// ⚠️ global 目录的 `scope_id` 是 NULL,而 Postgres 的 `UNIQUE (scope, scope_id, name)`
/// 把 NULL 视作互不相同 —— 也就是说**数据库约束挡不住**同名的个人目录,
/// 必须在这里按 `created_by` 兜住(同时保证不同用户之间可以同名)。
async fn duplicate_name(db: &DatabaseConnection, scope: &str, scope_id: Option<Uuid>, name: &str, owner: Uuid, exclude: Option<Uuid>) -> Result<Option<wiki_folders::Model>, WikiError> {
    let mut q = wiki_folders::Entity::find().filter(wiki_folders::Column::Scope.eq(scope)).filter(wiki_folders::Column::Name.eq(name));
    q = match scope_id {
        Some(id) => q.filter(wiki_folders::Column::ScopeId.eq(id)),
        None => q.filter(wiki_folders::Column::ScopeId.is_null()).filter(wiki_folders::Column::CreatedBy.eq(owner)),
    };
    if let Some(id) = exclude {
        q = q.filter(wiki_folders::Column::Id.ne(id));
    }
    Ok(q.one(db).await?)
}

async fn count_docs(db: &DatabaseConnection, folder_id: Uuid) -> Result<i64, WikiError> {
    Ok(wikis::Entity::find()
        .filter(wikis::Column::DeletedAt.is_null())
        .filter(wikis::Column::FolderId.eq(folder_id))
        .all(db)
        .await?
        .len() as i64)
}

fn to_folder_view(m: wiki_folders::Model, doc_count: i64) -> WikiFolderView {
    WikiFolderView {
        id: m.id,
        name: m.name,
        scope: m.scope,
        scope_id: m.scope_id,
        created_by: m.created_by,
        created_at: m.created_at,
        updated_at: m.updated_at,
        doc_count,
    }
}

fn map_err(e: WikiError) -> AppError {
    match e {
        WikiError::NotFound => AppError::not_found("目录不存在"),
        WikiError::GrantNotFound => AppError::not_found("授权不存在"),
        WikiError::Forbidden => AppError::forbidden("没有权限"),
        WikiError::InvalidInput(msg) => AppError::bad_request(msg),
        WikiError::Database(err) => {
            tracing::error!(?err, "wiki folder database error");
            AppError::internal("数据库错误")
        }
        other => {
            tracing::error!(error = %other, "wiki folder unexpected error");
            AppError::internal("目录操作失败")
        }
    }
}
