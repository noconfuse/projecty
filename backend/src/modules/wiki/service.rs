//! Wiki 文档服务:项目级 Markdown 文档 CRUD、权限检查、Yrs 真源初始化。

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use projecty_entity::{
    department_closure, departments, operation_logs, project_department_grants, project_members, project_statuses, projects, task_handovers, task_wiki_links, tasks, user_departments, users,
    wiki_crdt, wiki_folder_grants, wiki_folders, wiki_grants, wiki_references, wikis,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait,
    sea_query::{Expr, ExprTrait, Func, SimpleExpr},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::application::authz;
use crate::common::{like_pattern, snippet_around};
use crate::domain::permissions::{EffectiveProjectRole, ProjectRole, SystemRole};
use crate::http::extractors::CurrentUser;

use super::ast::extract_plain_text;
use super::blame;
use super::crdt::{decode_state, encode_state, init_markdown_doc, markdown_source, render_markdown_ast};

#[derive(Debug, thiserror::Error)]
pub enum WikiError {
    #[error("文档不存在")]
    NotFound,
    #[error("没有访问权限")]
    Forbidden,
    #[error("授权不存在")]
    GrantNotFound,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("版本冲突：当前版本为 {current}")]
    VersionConflict { current: i32 },
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
    #[error("CRDT 操作失败：{0}")]
    Crdt(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct WikiView {
    pub id: Uuid,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    /// 文档所在目录(wiki_folders.id),未分类为 None
    pub folder_id: Option<Uuid>,
    /// 当前用户能否改这篇文档(移动 / 改名 / 编辑正文)。
    ///
    /// 前端侧栏靠它决定「这篇能不能拖」—— 权限口径与 `check_permission(Write)`
    /// **完全一致**,前端自己算不出来:除了创建者和超管,还有用户级授权、
    /// 部门继承授权、项目角色三条路径,都只在服务端可见。
    pub can_write: bool,
    /// scope='department' 时的归属部门名称(列表徽章展示用)
    pub scope_name: Option<String>,
    /// 仅 scope='global' 有意义:private | public
    pub visibility: String,
    pub kind: String,
    pub title: String,
    pub slug: Option<String>,
    pub content_ast: Option<Value>,
    pub version: i32,
    pub last_modified_by: Option<Uuid>,
    pub last_modified_at: DateTime<Utc>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    /// 是不是**随二进制内置**的只读内容(产品使用手册),即 `builtin_key` 非空。
    ///
    /// 为什么要把这个暴露给前端:内置手册的 `scope` 是 `global`(= 「个人」那个 scope),
    /// 只是给它单独建了个目录。前端若只看 `scope`,就会把手册当成用户的个人文档
    /// (侧栏挂在「个人文档」分组下、首页标成「个人」)。
    /// 暴露 `builtin_key` 本身没必要(键名是内部标识),一个布尔就够前端分栏。
    pub is_builtin: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WikiDetailView {
    #[serde(flatten)]
    pub view: WikiView,
    pub crdt_state: Option<Vec<u8>>,
    pub state_vector: Option<Vec<u8>>,
    /// markdown 原文: content_ast 是有损派生视图, 前端降级播种/展示须用原文
    pub markdown: String,
}

/// 纯 markdown 内容视图：面向 agent / MCP 场景，屏蔽 CRDT 细节。
#[derive(Debug, Clone, Serialize)]
pub struct WikiContentView {
    pub wiki_id: Uuid,
    pub title: String,
    pub version: i32,
    pub content: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateWikiInput {
    pub scope: String,
    /// scope='project' 时必填(项目 id);scope='department' 时必填(部门 id,仅限自己所属部门);scope='global' 时忽略
    pub scope_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub source: Option<String>,
    /// 仅 scope='global' | 'department' 有意义:private(默认) / public / internet;
    /// 项目文档恒为 private(权限来自项目成员,见下面 `create` 的 match)
    pub visibility: Option<String>,
    /// 可选:放进哪个目录。目录的 scope / scope_id 必须与文档一致
    pub folder_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateWikiInput {
    pub title: Option<String>,
    /// 仅创建者(或超管)可改,且仅 scope='global' | 'department' 支持:private / public / internet
    /// ⚠️ 比 Write 更严:部门成员能改正文,但不能把部门文档公开出去(见 `update` 的 Forbidden)
    pub visibility: Option<String>,
    /// 移动文档到别的目录,三态:字段缺席 = 不动 / null = 移出目录(回到「未分类」)/ 给 id = 移到该目录
    #[serde(default, deserialize_with = "double_option")]
    pub folder_id: Option<Option<Uuid>>,
}

/// `Option<Option<T>>` 的 serde 适配:区分「字段缺席」与「显式 null」。
/// serde 默认把两者都解成外层 `None`;配 `#[serde(default)]` 后:
/// 缺席 → 默认值 `None`;null → `Some(None)`;有值 → `Some(Some(v))`。
fn double_option<'de, D, T>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Deserialize::deserialize(de).map(Some)
}

// ---------- 权限 ----------

pub enum WikiPerm {
    Read,
    Write,
}

/// 内置文档(`builtin_key` 非空,当前只有「产品使用手册」)**对任何人不可写,超管也不例外**。
///
/// 它由二进制随版本播种、升级时整篇重建(见 `modules/wiki/manual.rs`),所以这里不是
/// 「限制权限」,而是**关掉「写入」这个语义本身**:允许就地编辑,升级重建就会抹掉改动。
///
/// ⚠️ 判定必须落在每个权限出口的**超管旁路之前** —— `check_user_permission` 与
///    `PermContext::allows` 都是「超管 → 直接 true」,晚一步判就等于没判。
/// ⚠️ 只挡 `Write`:`Read` 是手册存在的意义,全员可读。
#[inline]
pub fn is_builtin_readonly(wiki: &wikis::Model) -> bool {
    wiki.builtin_key.is_some()
}

pub async fn check_permission(db: &DatabaseConnection, user_id: Uuid, wiki: &wikis::Model, required: WikiPerm) -> Result<bool, WikiError> {
    if wiki.deleted_at.is_some() {
        return Ok(false);
    }
    // 内置文档只读:先于一切 scope 判定(理由见 is_builtin_readonly)
    if is_builtin_readonly(wiki) && matches!(&required, WikiPerm::Write) {
        return Ok(false);
    }
    match wiki.scope.as_str() {
        "global" | "department" => check_kb_permission(db, user_id, wiki, &required).await,
        "project" => {
            // 可见范围放宽读(与 kb 口径一致):public/internet 的项目文档登录用户全员可读。
            // 只放宽 Read —— Write 恒由项目成员资格决定,拨可见范围不会授出写权限。
            if matches!(&required, WikiPerm::Read) && matches!(wiki.visibility.as_str(), "public" | "internet") {
                return Ok(true);
            }
            let Some(project_id) = wiki.scope_id else {
                return Ok(false);
            };
            // 与任务权限同口径:直接授权 + 部门授权取最强。
            // 此前只查 project_members 直接授权,经部门授权进入项目的成员看不到项目文档。
            let role = authz::resolve_effective_project_role(db, user_id, project_id).await?;
            Ok(match required {
                WikiPerm::Read => role.can_read_project(),
                WikiPerm::Write => role.can_create_task(),
            })
        }
        _ => Ok(wiki.created_by == user_id),
    }
}

/// 权限检查(含超管旁路):super_admin 对所有文档全权,与 departments/search 等模块一致。
///
/// ⚠️ 内置文档(产品使用手册)是唯一例外:它对**任何人**都不可写,超管旁路也不放行 ——
///    所以只读判定必须写在旁路**之前**。
pub async fn check_user_permission(db: &DatabaseConnection, current_user: &CurrentUser, wiki: &wikis::Model, required: WikiPerm) -> Result<bool, WikiError> {
    if is_builtin_readonly(wiki) && matches!(&required, WikiPerm::Write) {
        return Ok(false);
    }
    if current_user.system_role.is_super_admin() {
        return Ok(true);
    }
    check_permission(db, current_user.user_id, wiki, required).await
}

/// 知识库权限(global 个人文档 + department 部门文档)。判定顺序:
/// 1. 创建者全权
/// 2. 文档上的用户级授权:命中即返回(覆盖语义,可将本部门成员降级为只读)
/// 3. 结构性可见性:department 按部门归属;可见范围 public / internet 放宽到全员可读
/// 4. 部门授权:文档上的优先,文档上没有才用目录上的
/// 5. 目录的用户级授权:兜底(文档上没有针对我的用户级授权时才参与)
/// 最后 3 / 4 / 5 取最高。
///
/// ⚠️ 口径必须与 `PermContext::kb_allows` 一致 —— 那边是列表/搜索的批量版。
///    两边漂移的表现是「列表里看不到这篇文档,但直接打开链接能看」。
async fn check_kb_permission(db: &DatabaseConnection, user_id: Uuid, wiki: &wikis::Model, required: &WikiPerm) -> Result<bool, WikiError> {
    if wiki.created_by == user_id {
        return Ok(true);
    }
    // 用户级授权(文档):覆盖语义,命中即返回
    let user_grant = wiki_grants::Entity::find()
        .filter(wiki_grants::Column::WikiId.eq(wiki.id))
        .filter(wiki_grants::Column::GranteeType.eq("user"))
        .filter(wiki_grants::Column::GranteeId.eq(user_id))
        .filter(wiki_grants::Column::RevokedAt.is_null())
        .one(db)
        .await?;
    if let Some(g) = user_grant {
        return Ok(perm_allows(&g.perm, required));
    }

    let my_dept_ids: Vec<Uuid> = user_departments::Entity::find()
        .filter(user_departments::Column::UserId.eq(user_id))
        .filter(user_departments::Column::RevokedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.department_id)
        .collect();

    // 我所在部门 + 其全部祖先(closure 含自身 depth=0)。部门授权与目录授权共用这一份。
    let ancestor_ids: Vec<Uuid> = if my_dept_ids.is_empty() {
        Vec::new()
    } else {
        department_closure::Entity::find()
            .filter(department_closure::Column::DescendantId.is_in(my_dept_ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|c| c.ancestor_id)
            .collect()
    };

    // 结构性可见性(读=1,写=2)
    let mut best: u8 = 0;
    if wiki.scope == "department" {
        if let Some(dept_id) = wiki.scope_id {
            if my_dept_ids.contains(&dept_id) {
                best = 2; // 归属部门成员可写
            } else if !my_dept_ids.is_empty() {
                // 我所在部门 ∈ 归属部门的祖先(closure 含自身但上一步已排除自身)→ 读
                let ancestor_hit = department_closure::Entity::find()
                    .filter(department_closure::Column::DescendantId.eq(dept_id))
                    .filter(department_closure::Column::AncestorId.is_in(my_dept_ids.clone()))
                    .one(db)
                    .await?;
                if ancestor_hit.is_some() {
                    best = 1;
                }
            }
        }
    }
    // 可见范围:public = 登录用户全员可读,internet = 任何人可读(含未登录)。
    // ⚠️ 与部门结构**取最高**而不是替换 —— 本部门成员在公开的部门文档上仍然是可写(2)。
    // ⚠️ 「未登录」那条路不走本函数(它没有 user_id),见 `handlers::public_doc`。
    if matches!(wiki.visibility.as_str(), "public" | "internet") {
        best = std::cmp::max(best, 1);
    }

    // 部门授权:文档上的优先,文档上没有才用目录上的(「文档自己的优先,目录兜底」)
    let doc_dept_level = wiki_dept_grant_level(db, wiki.id, &ancestor_ids).await?;
    let dept_level = if doc_dept_level > 0 {
        doc_dept_level
    } else if let Some(folder_id) = wiki.folder_id {
        folder_dept_grant_level(db, folder_id, &ancestor_ids).await?
    } else {
        0
    };
    best = std::cmp::max(best, dept_level);

    // 目录的用户级授权:兜底。文档上的用户级授权在上面已经命中即返回了,
    // 能走到这里就说明「文档上没有针对我的用户级授权」。
    if let Some(folder_id) = wiki.folder_id {
        let folder_grant = wiki_folder_grants::Entity::find()
            .filter(wiki_folder_grants::Column::FolderId.eq(folder_id))
            .filter(wiki_folder_grants::Column::GranteeType.eq("user"))
            .filter(wiki_folder_grants::Column::GranteeId.eq(user_id))
            .filter(wiki_folder_grants::Column::RevokedAt.is_null())
            .one(db)
            .await?;
        if let Some(g) = folder_grant {
            best = std::cmp::max(best, perm_level(&g.perm));
        }
    }

    Ok(match required {
        WikiPerm::Read => best >= 1,
        WikiPerm::Write => best >= 2,
    })
}

/// 某篇**文档**上的部门授权最高等级(只算授权部门 ∈ 我的部门祖先链的那些)。
async fn wiki_dept_grant_level(db: &DatabaseConnection, wiki_id: Uuid, ancestor_ids: &[Uuid]) -> Result<u8, WikiError> {
    if ancestor_ids.is_empty() {
        return Ok(0);
    }
    let rows = wiki_grants::Entity::find()
        .filter(wiki_grants::Column::WikiId.eq(wiki_id))
        .filter(wiki_grants::Column::GranteeType.eq("department"))
        .filter(wiki_grants::Column::GranteeId.is_in(ancestor_ids.iter().copied()))
        .filter(wiki_grants::Column::RevokedAt.is_null())
        .all(db)
        .await?;
    Ok(rows.iter().map(|g| perm_level(&g.perm)).max().unwrap_or(0))
}

/// 某个**目录**上的部门授权最高等级。口径与 `wiki_dept_grant_level` 逐字对齐,只是换了张表。
async fn folder_dept_grant_level(db: &DatabaseConnection, folder_id: Uuid, ancestor_ids: &[Uuid]) -> Result<u8, WikiError> {
    if ancestor_ids.is_empty() {
        return Ok(0);
    }
    let rows = wiki_folder_grants::Entity::find()
        .filter(wiki_folder_grants::Column::FolderId.eq(folder_id))
        .filter(wiki_folder_grants::Column::GranteeType.eq("department"))
        .filter(wiki_folder_grants::Column::GranteeId.is_in(ancestor_ids.iter().copied()))
        .filter(wiki_folder_grants::Column::RevokedAt.is_null())
        .all(db)
        .await?;
    Ok(rows.iter().map(|g| perm_level(&g.perm)).max().unwrap_or(0))
}

fn perm_level(perm: &str) -> u8 {
    match perm {
        "write" => 2,
        "read" => 1,
        _ => 0,
    }
}

fn perm_allows(grant: &str, required: &WikiPerm) -> bool {
    match required {
        WikiPerm::Read => grant == "read" || grant == "write",
        WikiPerm::Write => grant == "write",
    }
}

// ---------- 批量权限预取(list/search 的 N+1 消除) ----------

/// 权限预取上下文:只依赖当前用户的数据(所在部门、部门祖先链)与候选文档的授权/项目角色
/// 在建上下文时按 id 集合一次取回,`allows` 走纯内存判定,SQL 总数与候选数量无关。
///
/// ⚠️ 判定口径与 `check_user_permission` / `check_kb_permission` **必须保持一致**,
///    改任何一边都要同步另一边。单点调用处(get/update/delete 等)仍走原函数 ——
///    那里有创建者 / 用户级授权的短路,比建一次上下文更省。
struct PermContext {
    is_super_admin: bool,
    user_id: Uuid,
    /// 用户直接所属部门(未吊销)
    my_dept_ids: HashSet<Uuid>,
    /// 我的部门沿 department_closure 向上的祖先集合(closure 含自身 depth=0)
    dept_ancestor_ids: HashSet<Uuid>,
    /// 候选 department 文档中,「我的部门 ∈ 归属部门祖先链」的归属部门集合(结构性读的依据)
    ancestor_hit_dept_ids: HashSet<Uuid>,
    /// wiki_id -> 活跃的用户级授权 perm(覆盖语义,命中即返回)
    user_grants: HashMap<Uuid, String>,
    /// wiki_id -> 经部门祖先链可见的部门授权最高等级(读=1,写=2)
    dept_grant_levels: HashMap<Uuid, u8>,
    /// wiki_id -> **文档所在目录**上的用户级授权 perm(兜底用,见 `kb_allows`)
    folder_user_grants: HashMap<Uuid, String>,
    /// wiki_id -> **文档所在目录**上的部门授权最高等级
    folder_dept_grant_levels: HashMap<Uuid, u8>,
    /// 候选集里 folder_id 非空的文档:wiki_id -> folder_id(把目录授权按文档归位用)
    folder_of_wiki: HashMap<Uuid, Uuid>,
    /// project_id -> 有效项目角色(直接授权 + 部门授权取最强,合成走 authz)
    project_roles: HashMap<Uuid, EffectiveProjectRole>,
}

impl PermContext {
    async fn load(db: &DatabaseConnection, current_user: &CurrentUser, candidates: &[wikis::Model]) -> Result<Self, WikiError> {
        let mut ctx = Self {
            is_super_admin: current_user.system_role.is_super_admin(),
            user_id: current_user.user_id,
            my_dept_ids: HashSet::new(),
            dept_ancestor_ids: HashSet::new(),
            ancestor_hit_dept_ids: HashSet::new(),
            user_grants: HashMap::new(),
            dept_grant_levels: HashMap::new(),
            folder_user_grants: HashMap::new(),
            folder_dept_grant_levels: HashMap::new(),
            folder_of_wiki: HashMap::new(),
            project_roles: HashMap::new(),
        };
        // 超管对所有文档全权(与 check_user_permission 的旁路一致),无需预取
        if ctx.is_super_admin {
            return Ok(ctx);
        }
        ctx.my_dept_ids = user_departments::Entity::find()
            .filter(user_departments::Column::UserId.eq(ctx.user_id))
            .filter(user_departments::Column::RevokedAt.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|m| m.department_id)
            .collect();
        // 我的部门及其全部祖先(closure 含自身,depth=0),与 check_kb_permission 的 ancestor_ids 同口径
        if !ctx.my_dept_ids.is_empty() {
            ctx.dept_ancestor_ids = department_closure::Entity::find()
                .filter(department_closure::Column::DescendantId.is_in(ctx.my_dept_ids.iter().copied()))
                .all(db)
                .await?
                .into_iter()
                .map(|c| c.ancestor_id)
                .collect();
        }
        let wiki_ids: Vec<Uuid> = candidates.iter().map(|w| w.id).collect();
        if !wiki_ids.is_empty() {
            // 本批候选的全部活跃授权一次取回,内存分桶
            let grants = wiki_grants::Entity::find()
                .filter(wiki_grants::Column::WikiId.is_in(wiki_ids))
                .filter(wiki_grants::Column::RevokedAt.is_null())
                .all(db)
                .await?;
            for g in grants {
                match g.grantee_type.as_str() {
                    // 用户级授权:覆盖语义,allows 里命中即返回
                    "user" if g.grantee_id == ctx.user_id => {
                        ctx.user_grants.insert(g.wiki_id, g.perm);
                    }
                    // 部门授权:授权部门 ∈ 我的部门祖先链(closure 含自身),同一 wiki 多条取最高
                    "department" if ctx.dept_ancestor_ids.contains(&g.grantee_id) => {
                        let level = ctx.dept_grant_levels.entry(g.wiki_id).or_insert(0);
                        *level = std::cmp::max(*level, perm_level(&g.perm));
                    }
                    _ => {}
                }
            }
        }
        // 目录授权:候选文档所在目录的活跃授权一次取回,再按 wiki 归位。
        // 分桶口径与 `check_kb_permission` 的兜底逻辑一一对应。
        for w in candidates {
            if let Some(fid) = w.folder_id {
                ctx.folder_of_wiki.insert(w.id, fid);
            }
        }
        let folder_ids: Vec<Uuid> = ctx.folder_of_wiki.values().copied().collect();
        if !folder_ids.is_empty() {
            let folder_grants = wiki_folder_grants::Entity::find()
                .filter(wiki_folder_grants::Column::FolderId.is_in(folder_ids))
                .filter(wiki_folder_grants::Column::RevokedAt.is_null())
                .all(db)
                .await?;
            let mut by_folder: HashMap<Uuid, Vec<wiki_folder_grants::Model>> = HashMap::new();
            for g in folder_grants {
                by_folder.entry(g.folder_id).or_default().push(g);
            }
            // 先拷成 Vec 再遍历 —— 循环体里要可变借用 ctx
            let pairs: Vec<(Uuid, Uuid)> = ctx.folder_of_wiki.iter().map(|(k, v)| (*k, *v)).collect();
            for (wiki_id, folder_id) in pairs {
                let Some(rows) = by_folder.get(&folder_id) else { continue };
                for g in rows {
                    match g.grantee_type.as_str() {
                        "user" if g.grantee_id == ctx.user_id => {
                            ctx.folder_user_grants.insert(wiki_id, g.perm.clone());
                        }
                        "department" if ctx.dept_ancestor_ids.contains(&g.grantee_id) => {
                            let level = ctx.folder_dept_grant_levels.entry(wiki_id).or_insert(0);
                            *level = std::cmp::max(*level, perm_level(&g.perm));
                        }
                        _ => {}
                    }
                }
            }
        }
        // 「我的部门 ∈ 归属部门祖先链」的归属部门集合,与 check_kb_permission 的 ancestor_hit 同口径
        let dept_scope_ids: Vec<Uuid> = candidates.iter().filter(|w| w.scope == "department").filter_map(|w| w.scope_id).collect();
        if !ctx.my_dept_ids.is_empty() && !dept_scope_ids.is_empty() {
            ctx.ancestor_hit_dept_ids = department_closure::Entity::find()
                .filter(department_closure::Column::DescendantId.is_in(dept_scope_ids))
                .filter(department_closure::Column::AncestorId.is_in(ctx.my_dept_ids.iter().copied()))
                .all(db)
                .await?
                .into_iter()
                .map(|c| c.descendant_id)
                .collect();
        }
        // project 文档的有效角色:authz::resolve_effective_project_role 的批量版
        let project_ids: Vec<Uuid> = candidates.iter().filter(|w| w.scope == "project").filter_map(|w| w.scope_id).collect();
        ctx.project_roles = Self::load_project_roles(db, ctx.user_id, &project_ids, &ctx.dept_ancestor_ids).await?;
        Ok(ctx)
    }

    /// 批量版 `authz::resolve_effective_project_role`:直接授权一次 is_in 取回;
    /// 部门授权中「授权部门 ∈ 我的部门祖先链」与原实现的 closure JOIN 等价,
    /// 每项目取一行的排序键与原 SQL 的 `CASE role ... DESC LIMIT 1` 保持一致。
    async fn load_project_roles(db: &DatabaseConnection, user_id: Uuid, project_ids: &[Uuid], dept_ancestor_ids: &HashSet<Uuid>) -> Result<HashMap<Uuid, EffectiveProjectRole>, WikiError> {
        let mut roles = HashMap::new();
        if project_ids.is_empty() {
            return Ok(roles);
        }
        let mut direct: HashMap<Uuid, ProjectRole> = HashMap::new();
        for m in project_members::Entity::find()
            .filter(project_members::Column::ProjectId.is_in(project_ids.iter().copied()))
            .filter(project_members::Column::UserId.eq(user_id))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(db)
            .await?
        {
            if let Some(role) = parse_project_role(&m.role) {
                direct.insert(m.project_id, role);
            }
        }
        let mut department: HashMap<Uuid, (u8, String)> = HashMap::new();
        if !dept_ancestor_ids.is_empty() {
            for g in project_department_grants::Entity::find()
                .filter(project_department_grants::Column::ProjectId.is_in(project_ids.iter().copied()))
                .filter(project_department_grants::Column::DepartmentId.is_in(dept_ancestor_ids.iter().copied()))
                .filter(project_department_grants::Column::RevokedAt.is_null())
                .all(db)
                .await?
            {
                // 与原 SQL `ORDER BY CASE role WHEN 'member' THEN 2 WHEN 'viewer' THEN 1 ELSE 0 END DESC LIMIT 1` 同序
                let rank = match g.role.as_str() {
                    "member" => 2,
                    "viewer" => 1,
                    _ => 0,
                };
                match department.entry(g.project_id) {
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert((rank, g.role));
                    }
                    std::collections::hash_map::Entry::Occupied(mut e) => {
                        if rank > e.get().0 {
                            e.insert((rank, g.role));
                        }
                    }
                }
            }
        }
        for pid in project_ids {
            let role = authz::compute_effective_project_role(&authz::ProjectRoleInputs {
                system_role: SystemRole::User,
                direct_project_role: direct.get(pid).copied(),
                department_grant_role: department.get(pid).and_then(|(_, r)| parse_project_role(r)),
            });
            roles.insert(*pid, role);
        }
        Ok(roles)
    }

    /// 纯内存判定,口径与 `check_user_permission` 一致(超管旁路同样在最前)。
    fn allows(&self, wiki: &wikis::Model, required: &WikiPerm) -> bool {
        // ⚠️ 内置文档只读必须压过超管旁路,所以这一条写在 `is_super_admin` **之前**。
        if matches!(required, WikiPerm::Write) && is_builtin_readonly(wiki) {
            return false;
        }
        if self.is_super_admin {
            return true;
        }
        if wiki.deleted_at.is_some() {
            return false;
        }
        match wiki.scope.as_str() {
            "global" | "department" => self.kb_allows(wiki, required),
            "project" => {
                // 与 `check_permission` 的 project 分支同口径:可见范围只放宽读。
                if matches!(required, WikiPerm::Read) && matches!(wiki.visibility.as_str(), "public" | "internet") {
                    return true;
                }
                let Some(project_id) = wiki.scope_id else {
                    return false;
                };
                let role = self.project_roles.get(&project_id).copied().unwrap_or(EffectiveProjectRole::None);
                match required {
                    WikiPerm::Read => role.can_read_project(),
                    WikiPerm::Write => role.can_create_task(),
                }
            }
            _ => wiki.created_by == self.user_id,
        }
    }

    /// 纯内存版 `check_kb_permission`,分支顺序与之一一对应。
    fn kb_allows(&self, wiki: &wikis::Model, required: &WikiPerm) -> bool {
        if wiki.created_by == self.user_id {
            return true;
        }
        // 用户级授权(文档):覆盖语义,命中即返回
        if let Some(perm) = self.user_grants.get(&wiki.id) {
            return perm_allows(perm, required);
        }
        // 结构性可见性(读=1,写=2)
        let mut best: u8 = 0;
        if wiki.scope == "department" {
            if let Some(dept_id) = wiki.scope_id {
                if self.my_dept_ids.contains(&dept_id) {
                    best = 2; // 归属部门成员可写
                } else if self.ancestor_hit_dept_ids.contains(&dept_id) {
                    best = 1; // 祖先部门成员(递归)可读
                }
            }
        }
        // 可见范围 public / internet:登录用户全员可读(与部门结构取最高)
        if matches!(wiki.visibility.as_str(), "public" | "internet") {
            best = std::cmp::max(best, 1);
        }
        // 部门授权:文档上的优先,文档上没有才用目录上的
        let doc_dept = self.dept_grant_levels.get(&wiki.id).copied().unwrap_or(0);
        if doc_dept > 0 {
            best = std::cmp::max(best, doc_dept);
        } else if let Some(level) = self.folder_dept_grant_levels.get(&wiki.id) {
            best = std::cmp::max(best, *level);
        }
        // 目录的用户级授权:兜底(文档上的用户级授权已在上面命中即返回)
        if let Some(perm) = self.folder_user_grants.get(&wiki.id) {
            best = std::cmp::max(best, perm_level(perm));
        }
        match required {
            WikiPerm::Read => best >= 1,
            WikiPerm::Write => best >= 2,
        }
    }
}

/// 与 authz 内部解析同口径(那边是私有函数,批量路径在此复刻一份)。
fn parse_project_role(role: &str) -> Option<ProjectRole> {
    match role {
        "manager" => Some(ProjectRole::Manager),
        "member" => Some(ProjectRole::Member),
        "viewer" => Some(ProjectRole::Viewer),
        _ => None,
    }
}

/// 存活项目的 EXISTS 关联子查询:项目只做逻辑删除且不级联软删文档(为支持恢复项目),
/// 列表/搜索必须自己排除「所属项目已删除」的残留文档;归档项目不受影响,其文档仍可引用。
fn live_project_exists() -> SimpleExpr {
    let sub = sea_orm::sea_query::Query::select()
        .expr(Expr::val(1))
        .from(projects::Entity)
        .and_where(sea_orm::sea_query::ExprTrait::eq(
            Expr::col((projects::Entity, projects::Column::Id)),
            Expr::col((wikis::Entity, wikis::Column::ScopeId)),
        ))
        .and_where(projects::Column::DeletedAt.is_null())
        .to_owned();
    Expr::exists(sub)
}

/// 文档级授权的 EXISTS 关联子查询:`grantee_cond` 由调用方给出(用户=我 / 部门 ∈ 我的祖先链)。
fn doc_grant_exists(grantee_type: &'static str, grantee_cond: SimpleExpr) -> SimpleExpr {
    let sub = sea_orm::sea_query::Query::select()
        .expr(Expr::val(1))
        .from(wiki_grants::Entity)
        .and_where(sea_orm::sea_query::ExprTrait::eq(
            Expr::col((wiki_grants::Entity, wiki_grants::Column::WikiId)),
            Expr::col((wikis::Entity, wikis::Column::Id)),
        ))
        .and_where(wiki_grants::Column::GranteeType.eq(grantee_type))
        .and_where(grantee_cond)
        .and_where(wiki_grants::Column::RevokedAt.is_null())
        .to_owned();
    Expr::exists(sub)
}

/// 目录级授权的 EXISTS 关联子查询,与 `doc_grant_exists` 同构,关联键换成 folder_id。
fn folder_grant_exists(grantee_type: &'static str, grantee_cond: SimpleExpr) -> SimpleExpr {
    let sub = sea_orm::sea_query::Query::select()
        .expr(Expr::val(1))
        .from(wiki_folder_grants::Entity)
        .and_where(sea_orm::sea_query::ExprTrait::eq(
            Expr::col((wiki_folder_grants::Entity, wiki_folder_grants::Column::FolderId)),
            Expr::col((wikis::Entity, wikis::Column::FolderId)),
        ))
        .and_where(wiki_folder_grants::Column::GranteeType.eq(grantee_type))
        .and_where(grantee_cond)
        .and_where(wiki_folder_grants::Column::RevokedAt.is_null())
        .to_owned();
    Expr::exists(sub)
}

/// 「当前用户可能可读」的 SQL 超集(非超管搜索下推用):`PermContext::allows`/`kb_allows` 里
/// 所有 Read=true 的分支各对应一条 OR,只保证「不漏」——用户级授权的覆盖语义(命中即返回、
/// 可把继承来的权限降级)无法用一条 WHERE 表达,多取的部分由内存精确判定裁掉。
/// 价值:LIMIT 因此发生在权限过滤**之后**,避免大表下前 N 条候选大多无权、有权文档漏召回。
/// 我的部门 id + 部门祖先链 id(closure 含自身 depth=0)。readable_superset 与 home 共用。
async fn dept_scope_ids(db: &DatabaseConnection, user_id: Uuid) -> Result<(Vec<Uuid>, Vec<Uuid>), WikiError> {
    let my_dept_ids: Vec<Uuid> = user_departments::Entity::find()
        .filter(user_departments::Column::UserId.eq(user_id))
        .filter(user_departments::Column::RevokedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.department_id)
        .collect();
    let dept_ancestor_ids: Vec<Uuid> = if my_dept_ids.is_empty() {
        Vec::new()
    } else {
        department_closure::Entity::find()
            .filter(department_closure::Column::DescendantId.is_in(my_dept_ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|c| c.ancestor_id)
            .collect()
    };
    Ok((my_dept_ids, dept_ancestor_ids))
}

async fn readable_superset(db: &DatabaseConnection, user_id: Uuid) -> Result<Condition, WikiError> {
    let (my_dept_ids, dept_ancestor_ids) = dept_scope_ids(db, user_id).await?;

    let mut cond = Condition::any()
        // 创建者(含未知 scope 的兜底分支)
        .add(wikis::Column::CreatedBy.eq(user_id))
        // public / internet 全员可读(对超集而言不必区分 scope,多取由内存裁)
        .add(wikis::Column::Visibility.is_in(["public", "internet"]))
        // 文档/目录上的用户级授权(任意 perm:覆盖语义由内存判定,这里只负责「可能可读」)
        .add(doc_grant_exists("user", wiki_grants::Column::GranteeId.eq(user_id)))
        .add(folder_grant_exists("user", wiki_folder_grants::Column::GranteeId.eq(user_id)))
        // 项目文档:我是项目成员(任意角色,无效角色由内存裁)
        .add(
            Condition::all().add(wikis::Column::Scope.eq("project")).add(
                wikis::Column::ScopeId.in_subquery(
                    sea_orm::sea_query::Query::select()
                        .column(project_members::Column::ProjectId)
                        .from(project_members::Entity)
                        .and_where(project_members::Column::UserId.eq(user_id))
                        .and_where(project_members::Column::RevokedAt.is_null())
                        .to_owned(),
                ),
            ),
        );
    if !dept_ancestor_ids.is_empty() {
        cond = cond
            // 文档/目录上的部门授权:授权部门 ∈ 我的部门祖先链
            .add(doc_grant_exists("department", wiki_grants::Column::GranteeId.is_in(dept_ancestor_ids.clone())))
            .add(folder_grant_exists("department", wiki_folder_grants::Column::GranteeId.is_in(dept_ancestor_ids.clone())))
            // 项目文档:项目对我的部门祖先链有授权
            .add(
                Condition::all().add(wikis::Column::Scope.eq("project")).add(
                    wikis::Column::ScopeId.in_subquery(
                        sea_orm::sea_query::Query::select()
                            .column(project_department_grants::Column::ProjectId)
                            .from(project_department_grants::Entity)
                            .and_where(project_department_grants::Column::DepartmentId.is_in(dept_ancestor_ids))
                            .and_where(project_department_grants::Column::RevokedAt.is_null())
                            .to_owned(),
                    ),
                ),
            );
    }
    if !my_dept_ids.is_empty() {
        // 部门文档结构性可见:归属部门 ∈ 我的部门的后代(closure 含自身 ⇒ 同时覆盖「归属部门=我的部门」)
        cond = cond.add(
            Condition::all().add(wikis::Column::Scope.eq("department")).add(
                wikis::Column::ScopeId.in_subquery(
                    sea_orm::sea_query::Query::select()
                        .column(department_closure::Column::DescendantId)
                        .from(department_closure::Entity)
                        .and_where(department_closure::Column::AncestorId.is_in(my_dept_ids))
                        .to_owned(),
                ),
            ),
        );
    }
    Ok(cond)
}

// ---------- CRUD ----------

pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser, scope: &str, scope_id: Option<Uuid>) -> Result<Vec<WikiView>, WikiError> {
    let mut q = wikis::Entity::find().filter(wikis::Column::DeletedAt.is_null()).filter(wikis::Column::Scope.eq(scope));
    if scope == "project" {
        q = q.filter(live_project_exists());
    }
    if let Some(id) = scope_id {
        q = q.filter(wikis::Column::ScopeId.eq(id));
    }
    let rows = q.order_by_desc(wikis::Column::LastModifiedAt).all(db).await?;
    // 权限上下文一次预取,循环内纯内存判定(消除逐条 check_user_permission 的 N+1)
    let perm_ctx = PermContext::load(db, current_user, &rows).await?;
    // 批量取部门名(department 文档徽章展示)
    let dept_ids: Vec<Uuid> = rows.iter().filter(|w| w.scope == "department").filter_map(|w| w.scope_id).collect();
    let dept_names: std::collections::HashMap<Uuid, String> = if dept_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        departments::Entity::find()
            .filter(departments::Column::Id.is_in(dept_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|d| (d.id, d.name))
            .collect()
    };
    let mut out = Vec::new();
    for w in rows {
        if perm_ctx.allows(&w, &WikiPerm::Read) {
            let can_write = perm_ctx.allows(&w, &WikiPerm::Write);
            let mut v = to_view(w, can_write);
            v.scope_name = v.scope_id.and_then(|id| dept_names.get(&id).cloned());
            out.push(v);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct WikiSearchHit {
    pub id: Uuid,
    pub title: String,
    pub version: i32,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    pub last_modified_at: DateTime<Utc>,
    pub snippet: String,
}

/// 全文搜索:标题 + search_vector(正文纯文本) 做大小写不敏感子串匹配,读权限过滤走批量预取的内存判定。
/// 中文关键字用 LOWER+LIKE 比 tsvector 分词更可靠;LOWER 匹配命中 pg_trgm GIN 表达式索引(m20261020_000089),
/// 大表下不退化为全表扫描。非超管把「可读超集」下推 SQL(`readable_superset`),LIMIT 因此发生在权限过滤
/// **之后**,避免大表下有权文档被无权候选挤掉;候选上限 100(超集会多取),内存精确裁到命中上限 20。
pub async fn search(db: &DatabaseConnection, current_user: &CurrentUser, keyword: &str, scope_id: Option<Uuid>) -> Result<Vec<WikiSearchHit>, WikiError> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Err(WikiError::InvalidInput("keyword 不能为空".into()));
    }
    let pattern = like_pattern(kw);
    let mut q = wikis::Entity::find()
        .filter(wikis::Column::DeletedAt.is_null())
        // 已删除项目的残留文档不进搜索结果(归档项目保留)
        .filter(Condition::any().add(wikis::Column::Scope.ne("project")).add(live_project_exists()))
        .filter(
            Condition::any()
                .add(Expr::expr(Func::lower(Expr::col(wikis::Column::Title))).like(&pattern))
                .add(Expr::expr(Func::lower(Expr::col(wikis::Column::SearchVector))).like(&pattern)),
        )
        .order_by_desc(wikis::Column::LastModifiedAt);
    if let Some(sid) = scope_id {
        q = q.filter(wikis::Column::ScopeId.eq(sid));
    }
    // 超管全权旁路(与 PermContext::load 的早退一致),无需下推
    if !current_user.system_role.is_super_admin() {
        q = q.filter(readable_superset(db, current_user.user_id).await?);
    }
    let candidates = q.limit(100).all(db).await?;
    // 权限上下文一次预取,循环内纯内存判定(消除逐条 check_user_permission 的 N+1);
    // 同时充当超集的精确兜底:裁掉被覆盖语义降级的用户级授权等多取部分
    let perm_ctx = PermContext::load(db, current_user, &candidates).await?;

    let mut hits = Vec::new();
    for wiki in candidates {
        if !perm_ctx.allows(&wiki, &WikiPerm::Read) {
            continue;
        }
        hits.push(WikiSearchHit {
            id: wiki.id,
            title: wiki.title.clone(),
            version: wiki.version,
            scope: wiki.scope.clone(),
            scope_id: wiki.scope_id,
            last_modified_at: wiki.last_modified_at,
            snippet: snippet_around(&format!("{}\n{}", wiki.title, wiki.search_vector.as_deref().unwrap_or("")), kw),
        });
        if hits.len() >= 20 {
            break;
        }
    }
    Ok(hits)
}

// ---------- 首页聚合 ----------

/// 每个分组返回的条数上限。各组查询按 2~3 倍取候选,经 PermContext 精确过滤后截到这个数。
const HOME_GROUP_LIMIT: usize = 8;

/// 首页分组里的一条文档条目(所有分组共用的最小信息)。
#[derive(Debug, Clone, Serialize)]
pub struct HomeDoc {
    pub wiki_id: Uuid,
    pub title: String,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub last_modified_at: DateTime<Utc>,
    /// 最后编辑者显示名(批量预取,无 N+1)
    pub last_modified_by_name: Option<String>,
    /// 分组特有上下文(前端直接显示):
    /// granted → "可读写"/"目录《交付模板》· 可阅读";my_tasks / review_tasks → "CSD-172 · 任务标题";
    /// managed_project → 项目名;其余分组 None
    pub context: Option<String>,
    /// granted 组专用:授权发生时间(前端「新授权」信号与 hero 候选池排序的依据)
    pub granted_at: Option<DateTime<Utc>>,
}

/// `GET /wikis/home` 的聚合返回。九个分组按「与人身相关性从高到低」排列:
/// 被授予 → 提到我 → 我负责的项目 → 待我评审 → 我的任务 → 我创建 → 我改过 → 全库最近 → 部门动态。
#[derive(Debug, Clone, Serialize)]
pub struct HomePayload {
    /// 最近被授予给我的(用户级+部门祖先链;文档级+目录继承的代表文档),按授权时间倒序
    pub granted: Vec<HomeDoc>,
    /// 别人写的、正文 @ 提到我的文档(wiki_references kind='user')
    pub mentioned: Vec<HomeDoc>,
    /// 我负责的项目(project_members role='manager')下的文档
    pub managed_project: Vec<HomeDoc>,
    /// 待我评审任务(状态列 category='review')关联的文档
    pub review_tasks: Vec<HomeDoc>,
    /// 我负责的进行中任务(category ∈ todo/active)关联的文档
    pub my_tasks: Vec<HomeDoc>,
    /// 我创建的
    pub created: Vec<HomeDoc>,
    /// 我改过的别人的文档(last_modified_by=我 且非我创建)
    pub edited: Vec<HomeDoc>,
    /// 全库最近更新(权限过滤后)
    pub recent: Vec<HomeDoc>,
    /// 部门动态(scope='department')
    pub dept: Vec<HomeDoc>,
}

/// 首页候选文档的统一基础过滤 + 排序 + 取数:
/// 未删除、非手册(文件头第 4 条:手册整批不进首页)、项目文档的项目未被删除(与 search 同口径);
/// `superset` 为非超管的可读超集(created / granted 组传 None —— 创建者与授权对象恒可读)。
async fn fetch_home_docs(db: &DatabaseConnection, superset: Option<&Condition>, extra: Condition, limit: u64) -> Result<Vec<wikis::Model>, WikiError> {
    let mut q = wikis::Entity::find()
        .filter(wikis::Column::DeletedAt.is_null())
        .filter(wikis::Column::BuiltinKey.is_null())
        .filter(Condition::any().add(wikis::Column::Scope.ne("project")).add(live_project_exists()))
        .filter(extra);
    if let Some(s) = superset {
        q = q.filter(s.clone());
    }
    Ok(q.order_by_desc(wikis::Column::LastModifiedAt).limit(limit).all(db).await?)
}

/// 「与我相关的任务」所关联的文档:`categories` 圈任务状态(进行中 todo/active、待评审 review),
/// `by_reviewer` 决定按 reviewer_id 还是 assignee_id 圈任务。每篇文档带**最近关联**任务的
/// (task_key, title) 上下文 —— 同一文档可能关联多个任务,最近关联的最能代表「现在为什么相关」。
async fn task_linked_docs(
    db: &DatabaseConnection,
    superset: Option<&Condition>,
    uid: Uuid,
    categories: &[&str],
    by_reviewer: bool,
) -> Result<(Vec<wikis::Model>, HashMap<Uuid, (String, String)>), WikiError> {
    let status_sub = sea_orm::sea_query::Query::select()
        .column(project_statuses::Column::Id)
        .from(project_statuses::Entity)
        .and_where(project_statuses::Column::Category.is_in(categories.iter().map(|s| s.to_string())))
        .to_owned();
    let mut tq = tasks::Entity::find().filter(tasks::Column::DeletedAt.is_null()).filter(tasks::Column::StatusId.in_subquery(status_sub));
    tq = if by_reviewer {
        tq.filter(tasks::Column::ReviewerId.eq(uid))
    } else {
        tq.filter(tasks::Column::AssigneeId.eq(uid))
    };
    let task_rows = tq.limit(300).all(db).await?;
    if task_rows.is_empty() {
        return Ok((Vec::new(), HashMap::new()));
    }
    let task_map: HashMap<Uuid, &tasks::Model> = task_rows.iter().map(|t| (t.id, t)).collect();
    let links = task_wiki_links::Entity::find()
        .filter(task_wiki_links::Column::TaskId.is_in(task_rows.iter().map(|t| t.id)))
        .order_by_desc(task_wiki_links::Column::CreatedAt)
        .limit(300)
        .all(db)
        .await?;
    let mut wiki_task: HashMap<Uuid, (String, String)> = HashMap::new();
    for l in links {
        if wiki_task.contains_key(&l.wiki_id) {
            continue;
        }
        let Some(t) = task_map.get(&l.task_id) else { continue };
        wiki_task.insert(l.wiki_id, (t.task_key.clone(), t.title.clone()));
        if wiki_task.len() >= HOME_GROUP_LIMIT * 3 {
            break;
        }
    }
    if wiki_task.is_empty() {
        return Ok((Vec::new(), HashMap::new()));
    }
    let docs = fetch_home_docs(db, superset, Condition::all().add(wikis::Column::Id.is_in(wiki_task.keys().copied())), (HOME_GROUP_LIMIT * 2) as u64).await?;
    Ok((docs, wiki_task))
}

/// 授予我的授权条目(granted 组的中间结构)。
struct GrantEntry {
    wiki_id: Uuid,
    granted_by: Uuid,
    granted_at: DateTime<Utc>,
    /// 'read' | 'write'
    perm: String,
    /// Some(目录名) → 目录级授权继承而来,展示为代表文档 + 目录上下文
    folder_name: Option<String>,
}

/// 最近授予我的文档:文档级授权直取,目录级授权取该目录下最近更新的一篇作为代表。
/// 同一文档/目录可能有多条授权(用户级+部门级),各取**最新**一条 —— 最新授权决定现在的级别。
/// 不加 readable_superset:授权本身就是读依据,精确兜底交给 PermContext(它能识别覆盖降级)。
async fn granted_entries(db: &DatabaseConnection, uid: Uuid, dept_ancestor_ids: &[Uuid]) -> Result<Vec<GrantEntry>, WikiError> {
    let mut doc_gc = Condition::any().add(Condition::all().add(wiki_grants::Column::GranteeType.eq("user")).add(wiki_grants::Column::GranteeId.eq(uid)));
    let mut folder_gc = Condition::any().add(
        Condition::all()
            .add(wiki_folder_grants::Column::GranteeType.eq("user"))
            .add(wiki_folder_grants::Column::GranteeId.eq(uid)),
    );
    if !dept_ancestor_ids.is_empty() {
        doc_gc = doc_gc.add(
            Condition::all()
                .add(wiki_grants::Column::GranteeType.eq("department"))
                .add(wiki_grants::Column::GranteeId.is_in(dept_ancestor_ids.iter().copied())),
        );
        folder_gc = folder_gc.add(
            Condition::all()
                .add(wiki_folder_grants::Column::GranteeType.eq("department"))
                .add(wiki_folder_grants::Column::GranteeId.is_in(dept_ancestor_ids.iter().copied())),
        );
    }
    let doc_grants = wiki_grants::Entity::find()
        .filter(doc_gc)
        .filter(wiki_grants::Column::RevokedAt.is_null())
        .order_by_desc(wiki_grants::Column::CreatedAt)
        .limit(40)
        .all(db)
        .await?;
    let folder_grants = wiki_folder_grants::Entity::find()
        .filter(folder_gc)
        .filter(wiki_folder_grants::Column::RevokedAt.is_null())
        .order_by_desc(wiki_folder_grants::Column::CreatedAt)
        .limit(20)
        .all(db)
        .await?;

    // 文档级:每篇取最新一条授权
    let mut doc_latest: HashMap<Uuid, &wiki_grants::Model> = HashMap::new();
    for g in &doc_grants {
        doc_latest.entry(g.wiki_id).or_insert(g);
        if doc_latest.len() >= HOME_GROUP_LIMIT * 2 {
            break;
        }
    }
    let live_docs: HashMap<Uuid, ()> = if doc_latest.is_empty() {
        HashMap::new()
    } else {
        fetch_home_docs(db, None, Condition::all().add(wikis::Column::Id.is_in(doc_latest.keys().copied())), (HOME_GROUP_LIMIT * 2) as u64)
            .await?
            .into_iter()
            .map(|w| (w.id, ()))
            .collect()
    };

    // 目录级:每个目录取最新一条授权 + 目录下最近一篇文档作代表
    let mut folder_latest: HashMap<Uuid, &wiki_folder_grants::Model> = HashMap::new();
    for g in &folder_grants {
        folder_latest.entry(g.folder_id).or_insert(g);
        if folder_latest.len() >= HOME_GROUP_LIMIT {
            break;
        }
    }
    let folder_ids: Vec<Uuid> = folder_latest.keys().copied().collect();
    let folder_names: HashMap<Uuid, String> = if folder_ids.is_empty() {
        HashMap::new()
    } else {
        wiki_folders::Entity::find()
            .filter(wiki_folders::Column::Id.is_in(folder_ids.clone()))
            .all(db)
            .await?
            .into_iter()
            .map(|f| (f.id, f.name))
            .collect()
    };
    let mut folder_rep: HashMap<Uuid, Uuid> = HashMap::new(); // folder_id → 代表文档 wiki_id
    if !folder_ids.is_empty() {
        // 已按 last_modified_at 倒序,每目录第一篇即代表
        for w in fetch_home_docs(db, None, Condition::all().add(wikis::Column::FolderId.is_in(folder_ids)), 60).await? {
            folder_rep.entry(w.folder_id.expect("folder_id is_in 查询的行必有 folder_id")).or_insert(w.id);
        }
    }

    let mut entries: Vec<GrantEntry> = Vec::new();
    for (wiki_id, g) in doc_latest {
        if live_docs.contains_key(&wiki_id) {
            entries.push(GrantEntry {
                wiki_id,
                granted_by: g.created_by,
                granted_at: g.created_at,
                perm: g.perm.clone(),
                folder_name: None,
            });
        }
    }
    for (folder_id, g) in folder_latest {
        if let Some(wiki_id) = folder_rep.get(&folder_id) {
            entries.push(GrantEntry {
                wiki_id: *wiki_id,
                granted_by: g.created_by,
                granted_at: g.created_at,
                perm: g.perm.clone(),
                folder_name: Some(folder_names.get(&folder_id).cloned().unwrap_or_default()),
            });
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.granted_at));
    entries.truncate(HOME_GROUP_LIMIT * 2);
    Ok(entries)
}

/// 首页聚合(`GET /wikis/home`)。一次查询返回九个分组,取代前端三趟 list + 全量内存排序
/// (原实现在库大后会逐行查权限,见前端 wiki/+page.svelte 文件头)。
///
/// 权限口径与 search **完全一致**:非超管走 readable_superset SQL 下推(减少取数),
/// 全部候选合并后 PermContext::load 一次预取、逐组 allows(Read) 精确兜底;
/// 「提到我」等信号**可能**提到我无权读的文档,不过滤就会泄漏标题。
pub async fn home(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<HomePayload, WikiError> {
    let uid = current_user.user_id;
    let is_admin = current_user.system_role.is_super_admin();
    let (_, dept_ancestor_ids) = dept_scope_ids(db, uid).await?;
    let superset = if is_admin { None } else { Some(readable_superset(db, uid).await?) };
    let ss = superset.as_ref();
    let cand = (HOME_GROUP_LIMIT * 2) as u64;

    // ---- 各组候选(组间会有重叠,最后统一去重做 PermContext 预取) ----
    let created = fetch_home_docs(db, None, Condition::all().add(wikis::Column::CreatedBy.eq(uid)), cand).await?;
    let edited = fetch_home_docs(db, ss, Condition::all().add(wikis::Column::LastModifiedBy.eq(uid)).add(wikis::Column::CreatedBy.ne(uid)), cand).await?;
    let recent = fetch_home_docs(db, ss, Condition::all(), cand).await?;
    let dept = fetch_home_docs(db, ss, Condition::all().add(wikis::Column::Scope.eq("department")), cand).await?;

    // 提到我:references 按落行时间倒序取回,去重后限候选数(整篇重建 ⇒ 一篇一行)
    let ref_rows = wiki_references::Entity::find()
        .filter(wiki_references::Column::Kind.eq("user"))
        .filter(wiki_references::Column::TargetId.eq(uid))
        .order_by_desc(wiki_references::Column::CreatedAt)
        .limit(200)
        .all(db)
        .await?;
    let mut mention_ids: Vec<Uuid> = Vec::new();
    for r in ref_rows {
        if !mention_ids.contains(&r.source_wiki_id) {
            mention_ids.push(r.source_wiki_id);
        }
        if mention_ids.len() >= HOME_GROUP_LIMIT * 3 {
            break;
        }
    }
    // 「提到我」的信号价值在**别人**写的文档里;自己 @ 自己没有信息量
    let mentioned = if mention_ids.is_empty() {
        Vec::new()
    } else {
        fetch_home_docs(db, ss, Condition::all().add(wikis::Column::Id.is_in(mention_ids)).add(wikis::Column::CreatedBy.ne(uid)), cand).await?
    };

    // 我负责的项目:名义 manager(project_members.role),生效 manager 的部门授权升权不在此展开
    let managed_pids: Vec<Uuid> = project_members::Entity::find()
        .filter(project_members::Column::UserId.eq(uid))
        .filter(project_members::Column::Role.eq("manager"))
        .filter(project_members::Column::RevokedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.project_id)
        .collect();
    let managed = if managed_pids.is_empty() {
        Vec::new()
    } else {
        fetch_home_docs(
            db,
            ss,
            Condition::all().add(wikis::Column::Scope.eq("project")).add(wikis::Column::ScopeId.is_in(managed_pids.clone())),
            cand,
        )
        .await?
    };

    let (my_task_docs, my_task_ctx) = task_linked_docs(db, ss, uid, &["todo", "active"], false).await?;
    let (review_docs, review_ctx) = task_linked_docs(db, ss, uid, &["review"], true).await?;

    let entries = granted_entries(db, uid, &dept_ancestor_ids).await?;

    // ---- 统一权限预取 + 精确兜底 ----
    let mut all: Vec<wikis::Model> = Vec::new();
    let mut seen: HashSet<Uuid> = HashSet::new();
    for w in created
        .iter()
        .chain(edited.iter())
        .chain(recent.iter())
        .chain(dept.iter())
        .chain(mentioned.iter())
        .chain(managed.iter())
        .chain(my_task_docs.iter())
        .chain(review_docs.iter())
    {
        if seen.insert(w.id) {
            all.push(w.clone());
        }
    }
    let grant_wiki_ids: Vec<Uuid> = entries.iter().map(|e| e.wiki_id).collect();
    let grant_docs: HashMap<Uuid, wikis::Model> = if grant_wiki_ids.is_empty() {
        HashMap::new()
    } else {
        wikis::Entity::find()
            .filter(wikis::Column::Id.is_in(grant_wiki_ids))
            .filter(wikis::Column::DeletedAt.is_null())
            .filter(wikis::Column::BuiltinKey.is_null())
            .all(db)
            .await?
            .into_iter()
            .map(|w| {
                if seen.insert(w.id) {
                    all.push(w.clone());
                }
                (w.id, w)
            })
            .collect()
    };
    let perm_ctx = PermContext::load(db, current_user, &all).await?;

    // ---- 展示名 / 项目名批量预取 ----
    let mut name_ids: HashSet<Uuid> = all.iter().filter_map(|w| w.last_modified_by).collect();
    name_ids.extend(entries.iter().map(|e| e.granted_by));
    let user_names: HashMap<Uuid, String> = if name_ids.is_empty() {
        HashMap::new()
    } else {
        users::Entity::find()
            .filter(users::Column::Id.is_in(name_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|u| (u.id, u.display_name))
            .collect()
    };
    let project_names: HashMap<Uuid, String> = if managed_pids.is_empty() {
        HashMap::new()
    } else {
        projects::Entity::find()
            .filter(projects::Column::Id.is_in(managed_pids))
            .all(db)
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect()
    };

    // ---- 组装 ----
    let to_doc = |w: &wikis::Model, context: Option<String>| HomeDoc {
        wiki_id: w.id,
        title: w.title.clone(),
        scope: w.scope.clone(),
        scope_id: w.scope_id,
        created_at: w.created_at,
        last_modified_at: w.last_modified_at,
        last_modified_by_name: w.last_modified_by.and_then(|id| user_names.get(&id).cloned()),
        context,
        granted_at: None,
    };
    let collect = |docs: Vec<wikis::Model>, ctx: &dyn Fn(&wikis::Model) -> Option<String>| -> Vec<HomeDoc> {
        docs.into_iter()
            .filter(|w| perm_ctx.allows(w, &WikiPerm::Read))
            .take(HOME_GROUP_LIMIT)
            .map(|w| to_doc(&w, ctx(&w)))
            .collect()
    };

    let granted: Vec<HomeDoc> = entries
        .into_iter()
        .filter_map(|e| {
            let w = grant_docs.get(&e.wiki_id)?;
            if !perm_ctx.allows(w, &WikiPerm::Read) {
                return None;
            }
            let perm_label = if e.perm == "write" { "可读写" } else { "可阅读" };
            let context = match &e.folder_name {
                Some(name) => Some(format!("目录《{name}》· {perm_label}")),
                None => Some(perm_label.to_string()),
            };
            let by_name = user_names.get(&e.granted_by).cloned();
            let mut doc = to_doc(w, context);
            doc.granted_at = Some(e.granted_at);
            // 授权人名塞进 context 尾部,前端一条行内展示
            if let (Some(name), Some(ctx)) = (by_name, &mut doc.context) {
                *ctx = format!("{name} 授权 · {ctx}");
            }
            Some(doc)
        })
        .take(HOME_GROUP_LIMIT)
        .collect();

    Ok(HomePayload {
        granted,
        mentioned: collect(mentioned, &|_| None),
        managed_project: collect(managed, &|w| w.scope_id.and_then(|id| project_names.get(&id).cloned())),
        review_tasks: collect(review_docs, &|w| review_ctx.get(&w.id).map(|(k, t)| format!("{k} · {t}"))),
        my_tasks: collect(my_task_docs, &|w| my_task_ctx.get(&w.id).map(|(k, t)| format!("{k} · {t}"))),
        created: collect(created, &|_| None),
        edited: collect(edited, &|_| None),
        recent: collect(recent, &|_| None),
        dept: collect(dept, &|_| None),
    })
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, input: CreateWikiInput) -> Result<WikiDetailView, WikiError> {
    if input.title.trim().is_empty() {
        return Err(WikiError::InvalidInput("标题不能为空".into()));
    }
    let scope_id = match input.scope.as_str() {
        "global" => None,
        "project" => {
            let project_id = input.scope_id.ok_or_else(|| WikiError::InvalidInput("项目文档必须提供 scope_id".into()))?;
            // 权限:与同文件 `check_permission` 的 project 分支**同口径** —— 写文档 = `can_create_task()`(Member+)。
            // ⚠️ 这条分支此前只校验 `scope_id` 非空、**一个权限判定都没有** ⇒ 任何登录账号只要拿到项目 UUID
            //    就能往该项目塞文档(连读都读不到的人也能写);且项目域没有「创建者全权」⇒ 他建完自己还删不掉。
            //    超管旁路与 `check_user_permission` 一致,放在这里(别把超管写进 project_members)。
            //    顺带:这条也会挡住「scope_id 指向不存在的项目」的写入(非超管)。
            if !current_user.system_role.is_super_admin() {
                let role = authz::resolve_effective_project_role(db, current_user.user_id, project_id).await?;
                if !role.can_create_task() {
                    let _ = write_wiki_blocked_log(db, current_user, "create", Some(project_id), None, format!("无项目写权限,创建文档「{}」被拦截", input.title.trim())).await;
                    return Err(WikiError::Forbidden);
                }
            }
            Some(project_id)
        }
        "department" => {
            let dept_id = input.scope_id.ok_or_else(|| WikiError::InvalidInput("部门文档必须提供 scope_id".into()))?;
            departments::Entity::find_by_id(dept_id)
                .filter(departments::Column::DeletedAt.is_null())
                .one(db)
                .await?
                .ok_or_else(|| WikiError::InvalidInput("部门不存在".into()))?;
            // 只能挂到自己直接所属的部门。
            // ⚠️ 超管例外 —— 与 `folders::create_folder` 的部门分支**逐字对齐**:
            //    那条旁路目录侧一直有,文档侧漏了(而 create_folder 的注释恰恰写着「与文档同口径」)。
            //    漏掉的表现:前端 `canWriteDept` = `isAdmin || 我直接所属` ⇒ 超管在**任意部门**
            //    都能看到「新建文档」入口,点下去却吃 400「只能挂到自己所属的部门」。
            //    ⚠️ 不要改成「把超管写进 user_departments」—— 那会让他出现在每个部门的成员列表里,
            //       并顺着 `project_department_grants` 拿到所有项目的部门角色。旁路放在授权层才干净。
            if !current_user.system_role.is_super_admin() {
                let membership = user_departments::Entity::find()
                    .filter(user_departments::Column::UserId.eq(current_user.user_id))
                    .filter(user_departments::Column::DepartmentId.eq(dept_id))
                    .filter(user_departments::Column::RevokedAt.is_null())
                    .one(db)
                    .await?;
                if membership.is_none() {
                    return Err(WikiError::InvalidInput("只能挂到自己所属的部门".into()));
                }
            }
            Some(dept_id)
        }
        other => return Err(WikiError::InvalidInput(format!("不支持的 scope: {other}"))),
    };
    // 可见范围:global(个人)与 department(部门)都支持;项目文档不支持(权限来自项目成员)。
    let visibility = match input.scope.as_str() {
        "global" | "department" => {
            let v = input.visibility.as_deref().unwrap_or("private");
            if !matches!(v, "private" | "public" | "internet") {
                return Err(WikiError::InvalidInput("visibility 仅支持 private/public/internet".into()));
            }
            v
        }
        _ => "private",
    };
    // 目录归属校验:目录必须存在,且 scope / scope_id 与文档完全一致
    let folder_id = match input.folder_id {
        Some(fid) => {
            let folder = wiki_folders::Entity::find_by_id(fid).one(db).await?.ok_or_else(|| WikiError::InvalidInput("目录不存在".into()))?;
            if folder.scope != input.scope || folder.scope_id != scope_id {
                return Err(WikiError::InvalidInput("目录与文档的归属不一致".into()));
            }
            // 内置目录(产品使用手册)**只能装内置文档**,而用户建不出内置文档 ⇒ 一律不许建进去。
            // ⚠️ 光看 scope 拦不住:手册目录的 scope 就是 `global`、`scope_id` 也是 NULL,
            //    和个人目录**长得一模一样**。不堵的话那篇文档会在侧栏**消失**
            //    (前端把内置目录从「个人文档」的目录列表里摘掉了 ⇒ `groupByFolder` 静默丢弃)。
            if super::manual::is_builtin_folder(db, fid).await? {
                return Err(WikiError::InvalidInput("不能放进内置手册的目录".into()));
            }
            Some(fid)
        }
        None => None,
    };
    let source = input.source.unwrap_or_default();
    let doc = init_markdown_doc(&source);
    let (crdt_state, state_vector) = encode_state(&doc);

    let txn = db.begin().await?;
    let now = Utc::now();
    let wiki_id = Uuid::now_v7();
    let ast = super::crdt::render_markdown_ast(&doc);
    let plain_text = extract_plain_text(&ast);
    let search_vector = format!("{} {}", input.title, plain_text).trim().to_owned();

    let wiki = wikis::ActiveModel {
        id: Set(wiki_id),
        scope: Set(input.scope),
        scope_id: Set(scope_id),
        folder_id: Set(folder_id),
        visibility: Set(visibility.to_owned()),
        kind: Set(input.kind),
        title: Set(input.title.trim().to_owned()),
        slug: Set(None),
        content_ast: Set(Some(ast)),
        search_vector: Set(Some(search_vector)),
        version: Set(1),
        // 用户建的文档永远不是内置文档；内置内容由 `wiki/manual.rs` 播种。
        builtin_key: Set(None),
        last_modified_by: Set(Some(current_user.user_id)),
        last_modified_at: Set(now),
        created_by: Set(current_user.user_id),
        created_at: Set(now),
        deleted_at: Set(None),
    };
    let inserted_wiki = wiki.insert(&txn).await?;

    let crdt = wiki_crdt::ActiveModel {
        wiki_id: Set(wiki_id),
        crdt_state: Set(crdt_state.clone()),
        state_vector: Set(state_vector.clone()),
        update_count: Set(0),
        // 新建文档的正文就是创建者填的 ⇒ 整篇归他（别写成「未标注」，那样一开篇就没作者）
        line_authors: Set(Some(blame::attributed_to(&source, current_user.user_id, now.timestamp()))),
        updated_at: Set(now),
    };
    crdt.insert(&txn).await?;

    write_wiki_log(&txn, current_user, wiki_id, "create", &inserted_wiki, now, serde_json::to_value(&inserted_wiki).ok()).await?;
    // 反链输入侧：新建时**也可能带正文**（`POST /wikis` 的 `source`），与 `update_content` 同款重建。
    // ⚠️ 前端两个「新建文档」入口都**不传 source**（正文留空，Notion 式）⇒ 平时这条不产生引用；
    //    但 API / agent 建**带正文**的文档时必须落表，否则「被引用于 N 篇」「正文提到」会缺这一篇。
    let newly_mentioned = refresh_references(&txn, wiki_id, &source).await?;
    txn.commit().await?;
    // ⚠️ 与 `update_content` 同口径：提交之后再发通知、失败静默（理由见那边的注释）。
    //    这里必须排在 `to_view(inserted_wiki, …)` **之前** —— 那一步会把 `inserted_wiki` move 走。
    let _ = notify_doc_mention(db, current_user.user_id, &inserted_wiki, &newly_mentioned).await;

    Ok(WikiDetailView {
        // 自己刚建的文档,必然可写(创建者全权)
        view: to_view(inserted_wiki, true),
        crdt_state: Some(crdt_state),
        state_vector: Some(state_vector),
        markdown: source,
    })
}

pub async fn get(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<WikiDetailView, WikiError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    if !check_user_permission(db, current_user, &wiki, WikiPerm::Read).await? {
        return Err(WikiError::Forbidden);
    }
    let crdt = wiki_crdt::Entity::find_by_id(wiki_id).one(db).await?;
    let can_write = check_user_permission(db, current_user, &wiki, WikiPerm::Write).await?;
    let mut view = to_view(wiki, can_write);
    if view.scope == "department"
        && let Some(dept_id) = view.scope_id
    {
        view.scope_name = departments::Entity::find_by_id(dept_id).one(db).await?.map(|d| d.name);
    }
    let markdown = crdt.as_ref().and_then(|c| decode_state(&c.crdt_state).ok()).map(|d| markdown_source(&d)).unwrap_or_default();
    Ok(WikiDetailView {
        view,
        crdt_state: crdt.as_ref().map(|c| c.crdt_state.clone()),
        state_vector: crdt.as_ref().map(|c| c.state_vector.clone()),
        markdown,
    })
}

pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid, input: UpdateWikiInput) -> Result<WikiView, WikiError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    if !check_user_permission(db, current_user, &wiki, WikiPerm::Write).await? {
        let _ = write_wiki_blocked_log(db, current_user, "update", wiki.scope_id, Some(wiki_id), format!("无写权限,更新文档「{}」被拦截", wiki.title)).await;
        return Err(WikiError::Forbidden);
    }
    // 移动目录:目标目录校验放在开事务之前(纯读)
    if let Some(Some(fid)) = input.folder_id {
        let folder = wiki_folders::Entity::find_by_id(fid).one(db).await?.ok_or_else(|| WikiError::InvalidInput("目录不存在".into()))?;
        if folder.scope != wiki.scope || folder.scope_id != wiki.scope_id {
            return Err(WikiError::InvalidInput("目录与文档的归属不一致".into()));
        }
        // 与 `create` 同一条纪律:不许把文档移进内置目录(否则它会在侧栏静默消失)。见那边的注释。
        if super::manual::is_builtin_folder(db, fid).await? {
            return Err(WikiError::InvalidInput("不能移进内置手册的目录".into()));
        }
    }
    let txn = db.begin().await?;
    let now = Utc::now();
    let mut active: wikis::ActiveModel = wiki.clone().into();
    if let Some(title) = input.title {
        active.title = Set(title.trim().to_owned());
        active.last_modified_at = Set(now);
        active.last_modified_by = Set(Some(current_user.user_id));
    }
    if let Some(vis) = input.visibility {
        // 可见范围切换是权限变更,仅创建者(或超管)可操作 —— 比 Write 更严:
        // 部门成员即便能编辑正文,也不能把部门文档公开出去。
        if wiki.created_by != current_user.user_id && !current_user.system_role.is_super_admin() {
            let _ = write_wiki_blocked_log(db, current_user, "update", wiki.scope_id, Some(wiki_id), format!("仅创建者可调整可见范围,「{}」被拦截", wiki.title)).await;
            return Err(WikiError::Forbidden);
        }
        // 个人/部门/项目文档都支持。项目文档的**结构性权限仍来自项目成员**(写权限不变),
        // 可见范围只是把「读」放宽出去:public=全公司登录可读,internet=免登录公开链接
        // (验收报告发给没账号的甲方这类场景)。仍仅创建者/超管可拨这个开关(上面已判)。
        if wiki.scope != "global" && wiki.scope != "department" && wiki.scope != "project" {
            return Err(WikiError::InvalidInput("仅个人/部门/项目文档支持可见范围调整".into()));
        }
        if !matches!(vis.as_str(), "private" | "public" | "internet") {
            return Err(WikiError::InvalidInput("visibility 仅支持 private/public/internet".into()));
        }
        active.visibility = Set(vis);
        active.last_modified_at = Set(now);
        active.last_modified_by = Set(Some(current_user.user_id));
    }
    if let Some(target) = input.folder_id {
        active.folder_id = Set(target);
        active.last_modified_at = Set(now);
        active.last_modified_by = Set(Some(current_user.user_id));
    }
    let updated = active.update(&txn).await?;
    write_wiki_log(&txn, current_user, wiki_id, "update", &updated, now, serde_json::to_value(&updated).ok()).await?;
    txn.commit().await?;
    // 上面第 488 行刚过了 Write 校验,能走到这里必然可写
    Ok(to_view(updated, true))
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<(), WikiError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    if !check_user_permission(db, current_user, &wiki, WikiPerm::Write).await? {
        let _ = write_wiki_blocked_log(db, current_user, "delete", wiki.scope_id, Some(wiki_id), format!("无写权限,删除文档「{}」被拦截", wiki.title)).await;
        return Err(WikiError::Forbidden);
    }
    // 交接单文档保护:如果被删的 wiki 是任务交接单的载体,且关联的任务都没被软删 → 拒绝。
    // 交接单文档只能从任务交接区块删(remove 接口会级联软删 wiki),或等任务被删后自动解除绑定。
    let handovers = task_handovers::Entity::find().filter(task_handovers::Column::WikiId.eq(wiki_id)).all(db).await?;
    if !handovers.is_empty() {
        let task_ids: Vec<Uuid> = handovers.iter().map(|h| h.task_id).collect();
        let active_tasks = tasks::Entity::find()
            .filter(tasks::Column::Id.is_in(task_ids))
            .filter(tasks::Column::DeletedAt.is_null())
            .count(db)
            .await?;
        if active_tasks > 0 {
            return Err(WikiError::InvalidInput("这是任务交接单文档,请在任务详情页的交接单区块里删除,或先删除任务。".to_owned()));
        }
    }
    let txn = db.begin().await?;
    let now = Utc::now();
    let mut active: wikis::ActiveModel = wiki.clone().into();
    active.deleted_at = Set(Some(now));
    active.last_modified_at = Set(now);
    active.last_modified_by = Set(Some(current_user.user_id));
    active.update(&txn).await?;
    write_wiki_log(&txn, current_user, wiki_id, "delete", &wiki, now, None).await?;
    txn.commit().await?;
    Ok(())
}

/// 读取纯 markdown 内容:从 wiki_crdt 真源解码,屏蔽 CRDT 细节。
/// 主要面向 agent / MCP 场景;返回 version 供写入时做乐观锁。
pub async fn read_content(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<WikiContentView, WikiError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    if !check_user_permission(db, current_user, &wiki, WikiPerm::Read).await? {
        return Err(WikiError::Forbidden);
    }
    let crdt = wiki_crdt::Entity::find_by_id(wiki_id).one(db).await?;
    let content = match crdt {
        Some(c) => {
            let doc = decode_state(&c.crdt_state).map_err(WikiError::Crdt)?;
            markdown_source(&doc)
        }
        None => String::new(),
    };
    Ok(WikiContentView {
        wiki_id: wiki.id,
        title: wiki.title,
        version: wiki.version,
        content,
    })
}

/// 导出前确保正文首行是 `# {title}`。
///
/// 新建文档的正文现在是**空的**(标题只存在于 `wikis.title`),所以导出的 .md
/// 必须在这里把标题补回去,否则文件会没有标题。首行已经是同名 H1 时原样返回。
fn ensure_leading_title(source: &str, title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        return source.to_owned();
    }
    let expected = format!("# {title}");
    let first = source.lines().find(|l| !l.trim().is_empty()).map(str::trim);
    if first == Some(expected.as_str()) {
        return source.to_owned();
    }
    if source.trim().is_empty() { format!("# {title}\n") } else { format!("# {title}\n\n{source}") }
}

/// 导出 Markdown 源文本:读权限即可,返回 (title, source)。
pub async fn export_markdown(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<(String, String), WikiError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    if !check_user_permission(db, current_user, &wiki, WikiPerm::Read).await? {
        return Err(WikiError::Forbidden);
    }
    let crdt = wiki_crdt::Entity::find_by_id(wiki_id).one(db).await?;
    let source = match crdt {
        Some(c) => {
            let doc = decode_state(&c.crdt_state).map_err(WikiError::Crdt)?;
            markdown_source(&doc)
        }
        None => String::new(),
    };
    // 正文里不再重复标题(见前端新建流程),在这里把标题补回导出的 .md
    let source = ensure_leading_title(&source, &wiki.title);
    // 导出是数据外泄路径，必须留痕（docs/13 L-6.3）
    write_wiki_op_log(
        db,
        current_user,
        &wiki,
        "export",
        "wiki",
        Some(wiki_id),
        format!("导出文档《{}》Markdown", wiki.title),
        serde_json::json!({ "format": "markdown", "bytes": source.len() }),
    )
    .await?;
    Ok((wiki.title, source))
}

/// 覆盖式保存:接收 markdown 源文本,重建 yrs Doc 真源,
/// 编码 crdt_state + state_vector,事务内更新 wikis + wiki_crdt,版本号 bump 1。
/// 用于前端手动保存(Ctrl+S / 失焦保存)或未来 WebSocket 初次同步。
/// base_version 为乐观锁:调用方声明基于哪个版本写入,不匹配则返回 VersionConflict(409)。
pub async fn update_content(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid, source: String, base_version: Option<i32>) -> Result<WikiDetailView, WikiError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    if !check_user_permission(db, current_user, &wiki, WikiPerm::Write).await? {
        let _ = write_wiki_blocked_log(db, current_user, "save", wiki.scope_id, Some(wiki_id), format!("无写权限,保存文档「{}」被拦截", wiki.title)).await;
        return Err(WikiError::Forbidden);
    }

    // 乐观锁:版本不匹配说明期间有人(或协作会话)改过,让调用方重读重试
    if let Some(bv) = base_version
        && bv != wiki.version
    {
        return Err(WikiError::VersionConflict { current: wiki.version });
    }

    // 重建 yrs Doc
    let doc = init_markdown_doc(&source);
    let (crdt_state, state_vector) = encode_state(&doc);
    let ast = render_markdown_ast(&doc);
    let plain_text = extract_plain_text(&ast);

    // 逐行作者：REST 保存是「整篇换成 source」，旧正文得从 `wiki_crdt` 解出来
    // （`wikis` 只存 AST，重建有损）。沿用旧标注，本次改动过的行归保存者 ——
    // 与协作路径同一套判据，不另立一套。
    // ⚠️ 这条路径只在协作断开时兜底触发（前端在协作在线时直接 return），多一次解码不影响正常编辑。
    let line_authors = match wiki_crdt::Entity::find_by_id(wiki_id).one(db).await? {
        Some(row) => {
            let old_text = decode_state(&row.crdt_state).map(|d| markdown_source(&d)).unwrap_or_default();
            let mut tracker = blame::Tracker::from_stored(row.line_authors.as_ref(), &old_text);
            tracker.apply(&old_text, &source, current_user.user_id, Utc::now().timestamp());
            Some(tracker.to_json())
        }
        None => None,
    };

    let txn = db.begin().await?;
    let now = Utc::now();
    let new_version = wiki.version + 1;

    let mut wiki_active: wikis::ActiveModel = wiki.clone().into();
    wiki_active.content_ast = Set(Some(ast.clone()));
    wiki_active.search_vector = Set(Some(plain_text));
    wiki_active.version = Set(new_version);
    wiki_active.last_modified_by = Set(Some(current_user.user_id));
    wiki_active.last_modified_at = Set(now);
    let updated_wiki = wiki_active.update(&txn).await?;

    // wiki_crdt 存在就 update,不存在就 insert
    let crdt_row = wiki_crdt::Entity::find_by_id(wiki_id).one(&txn).await?;
    if let Some(row) = crdt_row {
        let mut active: wiki_crdt::ActiveModel = row.clone().into();
        active.crdt_state = Set(crdt_state.clone());
        active.state_vector = Set(state_vector.clone());
        active.update_count = Set(0);
        active.line_authors = Set(line_authors.clone());
        active.updated_at = Set(now);
        active.update(&txn).await?;
    } else {
        wiki_crdt::ActiveModel {
            wiki_id: Set(wiki_id),
            crdt_state: Set(crdt_state.clone()),
            state_vector: Set(state_vector.clone()),
            update_count: Set(0),
            line_authors: Set(line_authors.clone()),
            updated_at: Set(now),
        }
        .insert(&txn)
        .await?;
    }

    write_wiki_log(&txn, current_user, wiki_id, "save", &updated_wiki, now, serde_json::to_value(&updated_wiki).ok()).await?;
    // 反链输入侧：用**保存时的 markdown** 重建引用（不能用 content_ast，见 extract_references）。
    // 返回值 = 这一轮**新出现**的 @人（站内通知用，见 docs/15 §9.7）。
    let newly_mentioned = refresh_references(&txn, wiki_id, &source).await?;
    txn.commit().await?;
    // ⚠️ 通知放在**提交之后**：① 通知失败不该回滚一次已经成功的保存；
    //    ② 在事务里吞掉错误会让 Postgres 把整个事务标记成 aborted，后面的 commit 反而会失败。
    let _ = notify_doc_mention(db, current_user.user_id, &updated_wiki, &newly_mentioned).await;

    Ok(WikiDetailView {
        // save 这条路径进来前已校验写权限(改不动的人连不上协作)
        view: to_view(updated_wiki, true),
        crdt_state: Some(crdt_state),
        state_vector: Some(state_vector),
        markdown: source,
    })
}

// ---------- 文档级授权(全局知识库) ----------

#[derive(Debug, Clone, Serialize)]
pub struct WikiGrantView {
    pub id: Uuid,
    pub wiki_id: Uuid,
    pub grantee_type: String,
    pub grantee_id: Uuid,
    pub grantee_name: String,
    pub perm: String,
    pub created_at: DateTime<Utc>,
    /// 这条授权来自哪一层(见 `list_grants`):
    /// - `doc`    文档自己的授权,可以在抽屉里收回;
    /// - `folder` 从**所在目录**继承来的,只能去目录上改 —— 所以前端不给「收回」按钮。
    pub source: String,
}

#[derive(Debug, Deserialize)]
pub struct AddGrantInput {
    /// user | department
    pub grantee_type: String,
    /// grantee_type=user 时按登录账号解析用户
    pub account: Option<String>,
    /// grantee_type=department 时的部门 id
    pub department_id: Option<Uuid>,
    /// read | write
    pub perm: String,
}

/// 授权管理仅限文档创建者;项目文档权限由项目成员(直接授权+部门授权)决定,不支持文档级授权。
/// global(个人)与 department(部门)文档均支持——grants 作为结构性可见性之外的例外通道。
async fn require_grant_manager(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<wikis::Model, WikiError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    // 内置文档(产品使用手册)**对任何人不可改,授权也不例外** —— 与 `check_user_permission`
    // 一样,**先于一切身份判定**(超管也不例外)。
    //
    // 为什么必须在这里堵:写权限闸门(`check_permission`)本来就永远拒内置文档的 Write,
    // 所以授出去的 `write` 是**空头支票**(受权人也写不了),**不构成越权**;但这条接口会
    // **落一行 `wiki_grants` + 写一条审计日志**(「新增文档《…》对 X 的 write 授权」)——
    // 对一份随二进制发布的只读文档,那是脏数据 + 审计里的假记录。
    // 前端 `canManageGrants` 也一起不给内置文档显示入口,这里是兜底。
    if is_builtin_readonly(&wiki) {
        return Err(WikiError::Forbidden);
    }
    if wiki.created_by != current_user.user_id && !current_user.system_role.is_super_admin() {
        return Err(WikiError::Forbidden);
    }
    if wiki.scope == "project" {
        return Err(WikiError::InvalidInput("项目文档权限由项目成员决定,不支持文档级授权".into()));
    }
    Ok(wiki)
}

async fn grantee_name(db: &DatabaseConnection, grantee_type: &str, grantee_id: Uuid) -> Result<String, WikiError> {
    if grantee_type == "user" {
        let u = users::Entity::find_by_id(grantee_id).one(db).await?;
        return Ok(u.map(|u| format!("{} ({})", u.display_name, u.account)).unwrap_or_else(|| "已删除用户".into()));
    }
    let d = departments::Entity::find_by_id(grantee_id).one(db).await?;
    Ok(d.map(|d| d.name).unwrap_or_else(|| "已删除部门".into()))
}

/// 批量版 `grantee_name`:一次 is_in 取回所有被授权人,消除授权列表逐条查 users/departments 的 N+1。
/// 返回 key 用**原始** (grantee_type, grantee_id),查不到的留给调用方按旧语义 fallback。
/// 单点 add/revoke 仍走上面的 `grantee_name`(只取一个名字,建 map 反而更费)。
pub(crate) async fn grantee_names(db: &DatabaseConnection, grantees: &[(String, Uuid)]) -> Result<HashMap<(String, Uuid), String>, WikiError> {
    let mut out = HashMap::new();
    if grantees.is_empty() {
        return Ok(out);
    }
    let user_pairs: Vec<(String, Uuid)> = grantees.iter().filter(|(t, _)| t == "user").cloned().collect();
    let dept_pairs: Vec<(String, Uuid)> = grantees.iter().filter(|(t, _)| t != "user").cloned().collect();
    let mut user_map = HashMap::new();
    if !user_pairs.is_empty() {
        let ids: Vec<Uuid> = user_pairs.iter().map(|(_, id)| *id).collect();
        user_map = users::Entity::find()
            .filter(users::Column::Id.is_in(ids))
            .all(db)
            .await?
            .into_iter()
            .map(|u| (u.id, format!("{} ({})", u.display_name, u.account)))
            .collect();
    }
    let mut dept_map = HashMap::new();
    if !dept_pairs.is_empty() {
        let ids: Vec<Uuid> = dept_pairs.iter().map(|(_, id)| *id).collect();
        dept_map = departments::Entity::find()
            .filter(departments::Column::Id.is_in(ids))
            .all(db)
            .await?
            .into_iter()
            .map(|d| (d.id, d.name))
            .collect();
    }
    for (t, id) in user_pairs {
        if let Some(name) = user_map.remove(&id) {
            out.insert((t, id), name);
        }
    }
    for (t, id) in dept_pairs {
        if let Some(name) = dept_map.remove(&id) {
            out.insert((t, id), name);
        }
    }
    Ok(out)
}

/// 与单条 `grantee_name` 同语义的 fallback（名字 map 未命中时，例如被授权人已删除）。
pub(crate) fn grantee_name_or(names: &HashMap<(String, Uuid), String>, grantee_type: &str, grantee_id: Uuid) -> String {
    names
        .get(&(grantee_type.to_owned(), grantee_id))
        .cloned()
        .unwrap_or_else(|| if grantee_type == "user" { "已删除用户".into() } else { "已删除部门".into() })
}

/// 列出这篇文档的授权。**包含从所在目录继承来的那些**(`source = "folder"`)——
/// 否则抽屉里显示「已授权 0 项」,而别人却能读,看起来就像权限系统坏了。
/// 继承来的只能在目录上收回,所以前端对它们不给「收回」按钮。
pub async fn list_grants(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<Vec<WikiGrantView>, WikiError> {
    let wiki = require_grant_manager(db, current_user, wiki_id).await?;
    let rows = wiki_grants::Entity::find()
        .filter(wiki_grants::Column::WikiId.eq(wiki_id))
        .filter(wiki_grants::Column::RevokedAt.is_null())
        .order_by_asc(wiki_grants::Column::CreatedAt)
        .all(db)
        .await?;
    // 目录继承的授权也一并返回（有目录时）。先把 doc + folder 两批授权都取回,
    // 汇总被授权人一次性批量取名,消除逐条 grantee_name 的 N+1。
    let folder_rows = if let Some(folder_id) = wiki.folder_id {
        wiki_folder_grants::Entity::find()
            .filter(wiki_folder_grants::Column::FolderId.eq(folder_id))
            .filter(wiki_folder_grants::Column::RevokedAt.is_null())
            .order_by_asc(wiki_folder_grants::Column::CreatedAt)
            .all(db)
            .await?
    } else {
        Vec::new()
    };
    let mut grantees: Vec<(String, Uuid)> = rows.iter().map(|g| (g.grantee_type.clone(), g.grantee_id)).collect();
    grantees.extend(folder_rows.iter().map(|g| (g.grantee_type.clone(), g.grantee_id)));
    let names = grantee_names(db, &grantees).await?;

    let mut out = Vec::with_capacity(rows.len() + folder_rows.len());
    for g in rows {
        out.push(WikiGrantView {
            id: g.id,
            wiki_id: g.wiki_id,
            grantee_type: g.grantee_type.clone(),
            grantee_id: g.grantee_id,
            grantee_name: grantee_name_or(&names, &g.grantee_type, g.grantee_id),
            perm: g.perm,
            created_at: g.created_at,
            source: "doc".to_owned(),
        });
    }
    for g in folder_rows {
        out.push(WikiGrantView {
            id: g.id,
            // 这里刻意填**文档** id 而不是目录 id:整个结构体表达的是「这篇文档的授权视图」,
            // 前端的去重按 (grantee_type, grantee_id) 走,不读这个字段。
            wiki_id,
            grantee_type: g.grantee_type.clone(),
            grantee_id: g.grantee_id,
            grantee_name: grantee_name_or(&names, &g.grantee_type, g.grantee_id),
            perm: g.perm,
            created_at: g.created_at,
            source: "folder".to_owned(),
        });
    }
    Ok(out)
}

/// 新增授权;同一 (wiki, grantee) 已有活跃授权时原地更新 perm(upsert)。
pub async fn add_grant(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid, input: AddGrantInput) -> Result<WikiGrantView, WikiError> {
    let wiki = require_grant_manager(db, current_user, wiki_id).await?;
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
            if u.id == wiki.created_by {
                return Err(WikiError::InvalidInput("创建者已拥有全部权限,无需授权".into()));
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

    let existing = wiki_grants::Entity::find()
        .filter(wiki_grants::Column::WikiId.eq(wiki_id))
        .filter(wiki_grants::Column::GranteeType.eq(&grantee_type))
        .filter(wiki_grants::Column::GranteeId.eq(grantee_id))
        .filter(wiki_grants::Column::RevokedAt.is_null())
        .one(db)
        .await?;
    // 显示名在事务外算好（grantee_name 只接受 &DatabaseConnection）
    let display_name = grantee_name(db, &grantee_type, grantee_id).await?;
    let old_perm = existing.as_ref().map(|g| g.perm.clone());

    // 授权变更与审计日志同事务（docs/13 L-6.3）：日志写不进则授权不落库
    let txn = db.begin().await?;
    let model = if let Some(g) = existing {
        let mut active: wiki_grants::ActiveModel = g.into();
        active.perm = Set(input.perm.clone());
        active.update(&txn).await?
    } else {
        wiki_grants::ActiveModel {
            id: Set(Uuid::now_v7()),
            wiki_id: Set(wiki_id),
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
        Some(old) => ("grant_updated", format!("更新文档《{}》对 {} 的授权：{} → {}", wiki.title, display_name, old, model.perm)),
        None => ("grant_created", format!("新增文档《{}》对 {} 的 {} 授权", wiki.title, display_name, model.perm)),
    };
    write_wiki_op_log(
        &txn,
        current_user,
        &wiki,
        action,
        "wiki_grant",
        Some(model.id),
        summary,
        serde_json::json!({
            "grantee_type": model.grantee_type.clone(),
            "grantee_id": model.grantee_id,
            "grantee_name": display_name.clone(),
            "perm": model.perm.clone(),
            "old_perm": old_perm,
        }),
    )
    .await?;
    txn.commit().await?;
    Ok(WikiGrantView {
        id: model.id,
        wiki_id: model.wiki_id,
        grantee_name: display_name,
        grantee_type: model.grantee_type,
        grantee_id: model.grantee_id,
        perm: model.perm,
        created_at: model.created_at,
        source: "doc".to_owned(),
    })
}

pub async fn revoke_grant(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid, grant_id: Uuid) -> Result<(), WikiError> {
    let wiki = require_grant_manager(db, current_user, wiki_id).await?;
    let grant = wiki_grants::Entity::find_by_id(grant_id)
        .filter(wiki_grants::Column::WikiId.eq(wiki_id))
        .filter(wiki_grants::Column::RevokedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::GrantNotFound)?;
    // 吊销与审计日志同事务（docs/13 L-6.3）：日志写不进则吊销不落库
    let display_name = grantee_name(db, &grant.grantee_type, grant.grantee_id).await?;
    let diff = serde_json::json!({
        "grantee_type": grant.grantee_type.clone(),
        "grantee_id": grant.grantee_id,
        "grantee_name": display_name.clone(),
        "perm": grant.perm.clone(),
    });
    let txn = db.begin().await?;
    let mut active: wiki_grants::ActiveModel = grant.into();
    active.revoked_at = Set(Some(Utc::now()));
    active.update(&txn).await?;
    write_wiki_op_log(
        &txn,
        current_user,
        &wiki,
        "grant_revoked",
        "wiki_grant",
        Some(grant_id),
        format!("吊销文档《{}》对 {} 的授权", wiki.title, display_name),
        diff,
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

// ---------- 工具 ----------

/// ⚠️ `can_write` 必须由调用方显式给出,故意不给默认值 ——
///    编译器会逼着每个调用点自己回答,不会有人漏掉一个「默认 false」。
fn to_view(m: wikis::Model, can_write: bool) -> WikiView {
    WikiView {
        id: m.id,
        scope: m.scope,
        scope_id: m.scope_id,
        folder_id: m.folder_id,
        can_write,
        scope_name: None,
        visibility: m.visibility,
        kind: m.kind,
        title: m.title,
        slug: m.slug,
        content_ast: m.content_ast,
        version: m.version,
        last_modified_by: m.last_modified_by,
        last_modified_at: m.last_modified_at,
        created_by: m.created_by,
        created_at: m.created_at,
        is_builtin: m.builtin_key.is_some(),
    }
}

/// 日志摘要 (docs/15 §5): 活动流直接展示 summary 原文, 用中文可读格式, 与 wiki_links 风格一致。
fn wiki_log_summary(action: &str, title: &str, version_span: Option<(i32, i32)>) -> String {
    match (action, version_span) {
        ("create", _) => format!("创建文档《{}》", title),
        ("update", _) => format!("更新文档《{}》", title),
        ("save", Some((from, to))) => format!("保存文档《{}》(v{} → v{})", title, from, to),
        ("save", None) => format!("保存文档《{}》", title),
        ("delete", _) => format!("删除文档《{}》", title),
        (other, _) => format!("{} 文档《{}》", other, title),
    }
}

/// 轻量日志（无 fan-out，docs/13 L-6.3）：授权/导出等不产生任务动态的 wiki 域操作。
#[allow(clippy::too_many_arguments)]
async fn write_wiki_op_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    wiki: &wikis::Model,
    action: &str,
    target_type: &str,
    target_id: Option<Uuid>,
    summary: String,
    diff: serde_json::Value,
) -> Result<(), sea_orm::DbErr> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: action.to_owned(),
            project_id: wiki.scope_id,
            task_id: None,
            target_type: target_type.to_owned(),
            target_id,
            summary,
            diff: Some(diff),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    Ok(())
}

/// 写操作被权限闸拦下(403)时的审计。与任务模块 `write_blocked_log` 同一思路:
/// `result = "blocked"`,action 对齐成功路径词汇(create/update/save/delete),
/// 让审计页能回答「谁、什么时候、想对哪篇文档干什么、被什么理由拦了」。
/// `project_id` 跟随同模块成功日志的口径(直接取 `wiki.scope_id`)。
async fn write_wiki_blocked_log(db: &DatabaseConnection, actor: &CurrentUser, action: &str, project_id: Option<Uuid>, wiki_id: Option<Uuid>, reason: String) -> Result<(), sea_orm::DbErr> {
    crate::modules::audit::writer::insert(
        db,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: action.to_owned(),
            project_id,
            task_id: None,
            target_type: "wiki".to_owned(),
            target_id: wiki_id,
            summary: reason,
            diff: None,
            snapshot: None,
            output_snapshot: None,
            result: Some("blocked"),
        },
    )
    .await?;
    Ok(())
}

/// 目录授权/收回的审计日志。与 `write_wiki_op_log` 同一出口(`audit::writer::insert`),
/// 区别是**没有 wiki 模型**可传 —— 受权对象是目录而不是文档。
///
/// `project_id` 恒为 `None`:目录只存在于 global / department 两个 scope
/// (项目目录不支持目录授权,见 `folders::require_folder_grant_manager`),
/// 而 `project_id` 这一列记的是**项目** id,不是部门 id。
#[allow(clippy::too_many_arguments)]
pub(super) async fn write_folder_op_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    action: &str,
    target_id: Option<Uuid>,
    summary: String,
    diff: serde_json::Value,
) -> Result<(), sea_orm::DbErr> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: action.to_owned(),
            project_id: None,
            task_id: None,
            target_type: "wiki_folder_grant".to_owned(),
            target_id,
            summary,
            diff: Some(diff),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    Ok(())
}

async fn write_wiki_log(
    txn: &sea_orm::DatabaseTransaction,
    actor: &CurrentUser,
    wiki_id: Uuid,
    action: &str,
    wiki: &wikis::Model,
    now: DateTime<Utc>,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), sea_orm::DbErr> {
    let diff = serde_json::json!({});
    // save 时 wiki.version 已 bump, from_version = 新版本 - 1 (与 fan-out diff 一致)
    let version_span = if action == "save" { Some((wiki.version - 1, wiki.version)) } else { None };
    crate::modules::audit::writer::insert(
        txn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: action.to_owned(),
            project_id: wiki.scope_id,
            task_id: None,
            target_type: "wiki".to_owned(),
            target_id: Some(wiki_id),
            summary: wiki_log_summary(action, &wiki.title, version_span),
            diff: Some(diff),
            snapshot: None,
            output_snapshot,
            result: None,
        },
    )
    .await?;
    fanout_task_logs(txn, actor, wiki_id, action, wiki, now).await?;
    Ok(())
}

/// 变更感知 fan-out (docs/15 §5): 反查 task_wiki_links, 对每个关联任务写一条带 task_id 的动态,
/// 任务活动流 (GET /tasks/{task_key}/logs) 自动可见。
/// save 动作 30min 节流: 同 wiki+actor+task 已有 save 动态则更新原行 (版本/时间推后), 不产生新行。
async fn fanout_task_logs(txn: &sea_orm::DatabaseTransaction, actor: &CurrentUser, wiki_id: Uuid, action: &str, wiki: &wikis::Model, now: DateTime<Utc>) -> Result<(), sea_orm::DbErr> {
    if wiki.scope != "project" {
        return Ok(());
    }
    let links = task_wiki_links::Entity::find().filter(task_wiki_links::Column::WikiId.eq(wiki_id)).all(txn).await?;
    if links.is_empty() {
        return Ok(());
    }
    let snapshot = serde_json::json!({ "wiki_id": wiki_id, "wiki_title": wiki.title, "version": wiki.version });
    let diff = match action {
        // update_content 版本 bump 1, from_version = 新版本 - 1
        "save" => serde_json::json!({ "from_version": wiki.version - 1, "to_version": wiki.version }),
        "delete" => serde_json::json!({ "wiki_title": wiki.title }),
        _ => serde_json::json!({}),
    };
    let task_ids: Vec<Uuid> = links.iter().map(|l| l.task_id).collect();
    // 是否**真的插入了新动态行**（save 的 30min 节流命中时只 UPDATE 原行）—— 通知只在真插入时发。
    let mut inserted_any = false;
    for link in links {
        if action == "save" {
            let recent = operation_logs::Entity::find()
                .filter(operation_logs::Column::Module.eq("wiki"))
                .filter(operation_logs::Column::Action.eq("save"))
                .filter(operation_logs::Column::TaskId.eq(link.task_id))
                .filter(operation_logs::Column::ActorUserId.eq(actor.user_id))
                .filter(operation_logs::Column::TargetId.eq(wiki_id))
                .filter(operation_logs::Column::CreatedAt.gte(now - Duration::minutes(30)))
                .order_by_desc(operation_logs::Column::CreatedAt)
                .one(txn)
                .await?;
            if let Some(row) = recent {
                // 保留原行的 from_version, 只推进 to_version / snapshot.version / 时间戳 / 摘要
                let from_version = row
                    .diff
                    .as_ref()
                    .and_then(|d| d.get("from_version"))
                    .and_then(|v| v.as_i64())
                    .map(|v| v as i32)
                    .unwrap_or(wiki.version - 1);
                let mut active: operation_logs::ActiveModel = row.into();
                active.snapshot = Set(Some(snapshot.clone()));
                active.diff = Set(Some(serde_json::json!({ "from_version": from_version, "to_version": wiki.version })));
                active.summary = Set(wiki_log_summary(action, &wiki.title, Some((from_version, wiki.version))));
                active.created_at = Set(now);
                active.update(txn).await?;
                continue;
            }
        }
        crate::modules::audit::writer::insert(
            txn,
            actor,
            crate::modules::audit::writer::AuditLogParams {
                module: "wiki",
                action: action.to_owned(),
                project_id: wiki.scope_id,
                task_id: Some(link.task_id),
                target_type: "wiki".to_owned(),
                target_id: Some(wiki_id),
                summary: wiki_log_summary(action, &wiki.title, if action == "save" { Some((wiki.version - 1, wiki.version)) } else { None }),
                diff: Some(diff.clone()),
                snapshot: Some(snapshot.clone()),
                output_snapshot: None,
                result: None,
            },
        )
        .await?;
        inserted_any = true;
    }
    // 站内通知 + 邮件（docs/15 §7）：只在**真的新增了动态行**时发 —— save 节流命中时
    // （只 UPDATE 原行）不重复发，与活动流的噪音控制口径一致。
    if inserted_any {
        notify_doc_change(txn, actor.user_id, wiki, action, &task_ids).await?;
    }
    Ok(())
}

/// 文档变更的站内通知（docs/15 §7）：接收人 = 关联任务的负责人 + 评审人 + 项目负责人。
/// 去重与「不通知操作者本人」由 `notify_doc_changed` 内部兜。
async fn notify_doc_change(txn: &sea_orm::DatabaseTransaction, actor_id: Uuid, wiki: &wikis::Model, action: &str, task_ids: &[Uuid]) -> Result<(), sea_orm::DbErr> {
    let Some(project_id) = wiki.scope_id else { return Ok(()) };
    let mut recipients: Vec<Uuid> = Vec::new();
    if !task_ids.is_empty() {
        let rows = tasks::Entity::find().filter(tasks::Column::Id.is_in(task_ids.to_vec())).all(txn).await?;
        for task in rows {
            recipients.extend(task.assignee_id);
            recipients.extend(task.reviewer_id);
        }
    }
    // 「项目负责人」= project_members 里 role=manager 且未撤销的
    // （与 alert_scanner::alert_recipients 同口径；`projects` 表本身没有 owner 列）。
    recipients.extend(
        project_members::Entity::find()
            .filter(project_members::Column::ProjectId.eq(project_id))
            .filter(project_members::Column::Role.eq("manager"))
            .filter(project_members::Column::RevokedAt.is_null())
            .all(txn)
            .await?
            .into_iter()
            .map(|m| m.user_id),
    );
    if recipients.is_empty() {
        return Ok(());
    }
    let Some(project) = projects::Entity::find_by_id(project_id).one(txn).await? else { return Ok(()) };
    let actor_name = users::Entity::find_by_id(actor_id).one(txn).await?.map(|u| u.display_name).unwrap_or_else(|| "某人".to_owned());
    let summary = doc_change_summary(action, &wiki.title, &actor_name, wiki.version);
    crate::modules::notifications::service::notify_doc_changed(txn, &recipients, actor_id, &actor_name, &project.project_key, wiki.id, summary).await?;
    Ok(())
}

/// 通知文案（与 `wiki_log_summary` 的活动流文案**刻意不同**：活动流是「谁做了什么」，
/// 通知要**点名文档标题**，因为收件人可能同时关心多个文档）。
fn doc_change_summary(action: &str, title: &str, actor_name: &str, version: i32) -> String {
    match action {
        "create" => format!("{actor_name} 创建了文档《{title}》"),
        "save" => format!("{actor_name} 修改了文档《{title}》（v{version}）"),
        "update" => format!("{actor_name} 更新了文档《{title}》"),
        "delete" => format!("{actor_name} 删除了文档《{title}》"),
        other => format!("{actor_name} {other} 了文档《{title}》"),
    }
}

// ---------- 文档引用 / 反向链接（docs/15 §8 的输入侧） ----------

/// 从 markdown 里抽出来的一条引用（= `wiki_references` 的一行）。
/// ⚠️ `Debug` 只为单测断言失败时能打出内容（私有结构体，derive 无外部影响）。
#[derive(Debug)]
struct ExtractedRef {
    kind: &'static str,
    target_id: Option<Uuid>,
    target_key: Option<String>,
}

/// 把**围栏代码块与行内代码**挖空。
///
/// 反链不需要精确，只需要「别把代码示例里的 `](/tasks/ALT6-12)` 当成真引用」——
/// 这与编辑器 chip 跳过 `code` mark 是同一个口径。
fn strip_code(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut in_fence = false;
    for line in markdown.split('\n') {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            out.push('\n');
            continue;
        }
        if in_fence {
            out.push('\n');
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find('`') {
            match rest[start + 1..].find('`') {
                Some(end) => {
                    out.push_str(&rest[..start]);
                    out.push(' ');
                    rest = &rest[start + 1 + end + 1..];
                }
                None => break,
            }
        }
        out.push_str(rest);
        out.push('\n');
    }
    out
}

/// 任务 key 的形状：`<前缀>-<数字>`，前缀 `[A-Z0-9-]{1,32}`、数字 `\d{1,6}`。
///
/// ⚠️ 与前端 `WikiEditor::TASK_LINK_RE`（`/^\/tasks\/([A-Z0-9-]{1,32}-\d{1,6})$/i`）**同一口径**：
/// 前缀**允许短横线**（`project_key` 本身可以含 `-`，如 `MY-PROJ` ⇒ `MY-PROJ-12`）。
/// ⚠️ 传进来的 key 必须已归一成大写（调用方 `to_ascii_uppercase`）。
fn is_task_key_shape(key: &str) -> bool {
    let Some(dash) = key.rfind('-') else { return false };
    let (prefix, digits) = (&key[..dash], &key[dash + 1..]);
    !prefix.is_empty()
        && prefix.len() <= 32
        && prefix.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'-')
        && !digits.is_empty()
        && digits.len() <= 6
        && digits.bytes().all(|c| c.is_ascii_digit())
}

/// 从**保存时的 markdown** 抽出三类引用：
/// 从**保存时的 markdown** 抽出三类引用：
/// - 文档链接 `](/wiki/<uuid>)` —— 与前端 `WikiEditor::insertDocLink` 写入的形状一致；
/// - 任务引用 `](/tasks/<key>)` —— 与前端 `WikiEditor::insertTaskLink` 写入的形状一致
///   （⚠️ **只认链接格式**；正文里裸写 `ALT6-12` **不算**引用，2026-10-09 改口径）；
/// - @人链接 `](/users/<uuid>)` —— 与 `WikiEditor::insertMention` 写入的形状一致。
///
/// ⚠️ 为什么不能用 `content_ast`：`ast::parse_markdown` 只收 `Event::Text`，
/// `Tag::Link` 的 href 被整个丢掉 ⇒ 库里根本没有链接地址。
///
/// ⚠️ 为什么不能用 `content_ast`：`ast::parse_markdown` 只收 `Event::Text`，
/// `Tag::Link` 的 href 被整个丢掉 ⇒ 库里根本没有链接地址。
fn extract_references(markdown: &str) -> Vec<ExtractedRef> {
    let text = strip_code(markdown);
    let mut out: Vec<ExtractedRef> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 1) 文档链接
    let mut i = 0usize;
    while i < text.len() {
        let Some(pos) = text[i..].find("](/wiki/") else { break };
        let start = i + pos + "](/wiki/".len();
        let rest = &text[start..];
        // ⚠️ 不能按固定 36 字节切：链接目标不一定是 UUID，切在中文字符中间会 panic。
        //    先按分隔符取候选串，再交给 `Uuid::parse_str` 判。
        let end = rest.find(|c: char| matches!(c, ')' | '/' | '?' | '#' | ' ' | '\n' | '\t')).unwrap_or(rest.len());
        if let Ok(uuid) = Uuid::parse_str(&rest[..end])
            && seen.insert(format!("wiki:{uuid}"))
        {
            out.push(ExtractedRef {
                kind: "wiki",
                target_id: Some(uuid),
                target_key: None,
            });
        }
        i = start + end.max(1);
    }

    // 2) 任务引用 —— **只认** `[KEY 标题](/tasks/<key>)` 这种链接（与前端
    //    `WikiEditor::insertTaskLink` 写入的形状一致）。⚠️ 2026-10-09 改口径（用户明确
    //    「引用任务只认链接格式」）：**不再扫裸文本 key** —— 正文里裸写 `ALT6-12` 不算引用、
    //    不再落 `wiki_references`；`COVID-19` 这类普通词也不会再被误记（旧口径会落一行，
    //    只是读侧精确匹配、永远显示不出来，但脏）。
    //    ⚠️ 与 1) 的 `](/wiki/` 前缀不同，不会互相误命中。
    let mut i = 0usize;
    while i < text.len() {
        let Some(pos) = text[i..].find("](/tasks/") else { break };
        let start = i + pos + "](/tasks/".len();
        let rest = &text[start..];
        // 同 1)：不能按固定字节切（key 允许短横线、链接目标不保证是 ASCII），先取候选串再校验形状。
        let end = rest.find(|c: char| matches!(c, ')' | '/' | '?' | '#' | ' ' | '\n' | '\t')).unwrap_or(rest.len());
        let key = rest[..end].to_ascii_uppercase();
        if is_task_key_shape(&key) && seen.insert(format!("task:{key}")) {
            out.push(ExtractedRef {
                kind: "task",
                target_id: None,
                target_key: Some(key),
            });
        }
        i = start + end.max(1);
    }

    // 3) @人 链接（docs/15 §9.7）—— 形状与前端 `WikiEditor::insertMention` 写入的**完全一致**：
    //    `[@名字](/users/<uuid>)`。⚠️ 与 1) 的 `](/wiki/` 前缀不同，不会互相误命中。
    let mut i = 0usize;
    while i < text.len() {
        let Some(pos) = text[i..].find("](/users/") else { break };
        let start = i + pos + "](/users/".len();
        let rest = &text[start..];
        // 同 1)：不能按固定 36 字节切（链接目标不一定是 UUID），先取候选串再交给 `Uuid::parse_str`。
        let end = rest.find(|c: char| matches!(c, ')' | '/' | '?' | '#' | ' ' | '\n' | '\t')).unwrap_or(rest.len());
        if let Ok(uuid) = Uuid::parse_str(&rest[..end])
            && seen.insert(format!("user:{uuid}"))
        {
            out.push(ExtractedRef {
                kind: "user",
                target_id: Some(uuid),
                target_key: None,
            });
        }
        i = start + end.max(1);
    }

    out
}

/// **整篇重建**这篇文档的引用行。
///
/// ⚠️⚠️ **凡是换掉正文的地方都要调** —— 当前有**三**处：
/// 1. REST 保存 `update_content`；
/// 2. 协作落库 `persist_ast_and_bump_version`（协作在线时前端**不走 REST**，只挂 REST 的话
///    反链永远不更新）；
/// 3. **版本回滚 `versions::restore_to_version`** —— 此前漏挂，表现是回滚后
///    「被引用于 N 篇」「正文提到」留下**幽灵条目或漏条目**（`docs/15` §9.3 当时只写了
///    「两条保存路径」）。
/// 新增任何「改正文」的路径时，先搜 `content_ast = Set` 把全集列出来，逐个对照有没有接上这里。
///
/// 返回值 = 这一轮**新出现**的 @人（用于站内通知，见 docs/15 §9.7）。
/// ⚠️ 回滚那条路径**故意不接**这个返回值（回滚是「恢复内容」，不是「刚提到了谁」）。
pub(super) async fn refresh_references<C: ConnectionTrait>(conn: &C, wiki_id: Uuid, markdown: &str) -> Result<Vec<Uuid>, sea_orm::DbErr> {
    // ⚠️ 必须在 delete **之前**把「上一轮的 @人」读出来：只有**新增**的人该收到通知，
    //    每次保存都通知一遍等于刷屏（同一批人反复被提醒）。
    let before: HashSet<Uuid> = wiki_references::Entity::find()
        .filter(wiki_references::Column::SourceWikiId.eq(wiki_id))
        .filter(wiki_references::Column::Kind.eq("user"))
        .all(conn)
        .await?
        .into_iter()
        .filter_map(|row| row.target_id)
        .collect();
    wiki_references::Entity::delete_many().filter(wiki_references::Column::SourceWikiId.eq(wiki_id)).exec(conn).await?;
    let refs = extract_references(markdown);
    if refs.is_empty() {
        return Ok(Vec::new());
    }
    let mut newly: Vec<Uuid> = Vec::new();
    for r in &refs {
        if r.kind == "user"
            && let Some(id) = r.target_id
            && !before.contains(&id)
            && !newly.contains(&id)
        {
            newly.push(id);
        }
    }
    let now = Utc::now();
    let rows: Vec<wiki_references::ActiveModel> = refs
        .into_iter()
        .map(|r| wiki_references::ActiveModel {
            id: Set(Uuid::now_v7()),
            source_wiki_id: Set(wiki_id),
            kind: Set(r.kind.to_owned()),
            target_id: Set(r.target_id),
            target_key: Set(r.target_key),
            created_at: Set(now),
        })
        .collect();
    wiki_references::Entity::insert_many(rows).exec(conn).await?;
    Ok(newly)
}

/// @人 的站内通知（docs/15 §9.7）：只发**新增**的那些人。
///
/// ⚠️ **只通知「读得到这篇文档」的人**：@人 的候选池是**全公司**（`/departments/org-tree`），
///    而文档默认 `private` ⇒ 不过滤的话，被 @ 的人点进去只会拿到一个 403，
///    比「压根没收到通知」更让人困惑。
///    判据复用 `check_permission`（`check_user_permission` 下面那层，收 `user_id` 不用造
///    `CurrentUser`）；超管那条旁路只写在 `check_user_permission` 里，这里单独判一次。
/// ⚠️ 静默失败：通知写不进去不能拖垮一次**已经成功**的保存（与 webhook / 邮件同一口径）。
async fn notify_doc_mention(db: &DatabaseConnection, actor_id: Uuid, wiki: &wikis::Model, mentioned: &[Uuid]) -> Result<(), sea_orm::DbErr> {
    let mut recipients: Vec<Uuid> = Vec::new();
    for user_id in mentioned {
        if *user_id == actor_id {
            continue;
        }
        let Some(user) = users::Entity::find_by_id(*user_id).one(db).await? else { continue };
        let allowed = user.system_role == "super_admin" || check_permission(db, user.id, wiki, WikiPerm::Read).await.unwrap_or(false);
        if allowed {
            recipients.push(user.id);
        }
    }
    if recipients.is_empty() {
        return Ok(());
    }
    let actor_name = users::Entity::find_by_id(actor_id).one(db).await?.map(|u| u.display_name).unwrap_or_else(|| "某人".to_owned());
    let summary = format!("{actor_name} 在文档《{}》里提到了你", wiki.title);
    crate::modules::notifications::service::notify_doc_mentioned(db, &recipients, actor_id, &actor_name, wiki.id, summary).await
}

/// 任务页「正文提到」的一行（**来源**文档视角）。
///
/// 与 `BacklinkView` 分开：那边是「谁链接到这篇文档」（`kind='wiki'`），
/// 这边是「哪些文档的正文里写了这个任务编号」（`kind='task'`）——方向相反、用途不同。
#[derive(Debug, Clone, Serialize)]
pub struct DocMentionView {
    pub wiki_id: Uuid,
    pub title: String,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    pub version: i32,
    pub last_modified_at: DateTime<Utc>,
}

/// 「哪些文档的正文里提到了这个任务」（docs/15 §9.4 收尾：`kind='task'` 的行原本只写不读）。
///
/// ⚠️ 任务可见性复用 `tasks::service::find_task`（与 `wiki_links` 同一口径），
/// 再**逐个来源文档做读权限校验** —— 否则会暴露「某篇你看不见的文档提到了这个任务」。
pub async fn list_task_mentions(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<Vec<DocMentionView>, WikiError> {
    let task = crate::modules::tasks::service::find_task(db, task_key, false).await.map_err(|_| WikiError::NotFound)?;

    let rows = wiki_references::Entity::find()
        .filter(wiki_references::Column::Kind.eq("task"))
        .filter(wiki_references::Column::TargetKey.eq(&task.task_key))
        .all(db)
        .await?;

    // 来源文档去重后一次 is_in 取回,权限上下文一次预取 —— 消除逐条
    // find_by_id + check_user_permission 的 N+1。allows 的口径与后者一致(见 PermContext 注释)。
    let mut seen: HashSet<Uuid> = HashSet::new();
    let source_ids: Vec<Uuid> = rows.iter().map(|r| r.source_wiki_id).filter(|id| seen.insert(*id)).collect();
    if source_ids.is_empty() {
        return Ok(Vec::new());
    }
    let sources: Vec<wikis::Model> = wikis::Entity::find()
        .filter(wikis::Column::Id.is_in(source_ids))
        .filter(wikis::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let perm_ctx = PermContext::load(db, current_user, &sources).await?;

    let mut out: Vec<DocMentionView> = Vec::new();
    for src in sources {
        if !perm_ctx.allows(&src, &WikiPerm::Read) {
            continue;
        }
        out.push(DocMentionView {
            wiki_id: src.id,
            title: src.title.clone(),
            scope: src.scope.clone(),
            scope_id: src.scope_id,
            version: src.version,
            last_modified_at: src.last_modified_at,
        });
    }
    out.sort_by(|a, b| b.last_modified_at.cmp(&a.last_modified_at));
    Ok(out)
}

/// 反向链接面板的一行（**来源**文档视角）。
///
/// ⚠️ 这里**没有** `kinds` 字段（2026-10-09 删）：它曾经是「引用形态」的数组，但查询已经
/// 按 `kind='wiki'` 过滤死 ⇒ 永远是 `["wiki"]`，前端也从不读它。`kind='task'` 的行目标是
/// **任务 key** 不是文档 id，结构上就不可能出现在反链里。
#[derive(Debug, Clone, Serialize)]
pub struct BacklinkView {
    pub source_wiki_id: Uuid,
    pub title: String,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    pub last_modified_at: DateTime<Utc>,
}

/// 反向链接（docs/15 §8）：哪些文档引用了这篇。
///
/// ⚠️ **对每个来源文档做读权限校验**：反链会暴露「某篇你根本看不见的文档提到了这篇」，
/// 只查 `wiki_references` 一行是不够的。来源批量取回 + `PermContext` 一次预取权限，
/// 循环内纯内存判定（原来逐个 find_by_id + check_user_permission 是 N+1）。
pub async fn list_backlinks(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<Vec<BacklinkView>, WikiError> {
    let target = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;
    if !check_user_permission(db, current_user, &target, WikiPerm::Read).await? {
        return Err(WikiError::Forbidden);
    }

    let rows = wiki_references::Entity::find()
        .filter(wiki_references::Column::Kind.eq("wiki"))
        .filter(wiki_references::Column::TargetId.eq(wiki_id))
        .all(db)
        .await?;

    // 自引用不算反链。同一篇来源只留一次 —— `extract_references` 已按目标去重，所以
    // 正常情况下一个来源只有一行；这里仍然显式去一次，免得以后解析器改成「按出现次数落行」。
    let mut sources: Vec<Uuid> = Vec::new();
    for r in rows {
        if r.source_wiki_id != wiki_id && !sources.contains(&r.source_wiki_id) {
            sources.push(r.source_wiki_id);
        }
    }

    // 与 list_task_mentions 同样批量化:来源一次 is_in 取回、权限一次预取,循环内纯内存判定。
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let source_docs: Vec<wikis::Model> = wikis::Entity::find()
        .filter(wikis::Column::Id.is_in(sources))
        .filter(wikis::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let perm_ctx = PermContext::load(db, current_user, &source_docs).await?;

    let mut out: Vec<BacklinkView> = Vec::new();
    for src in source_docs {
        if !perm_ctx.allows(&src, &WikiPerm::Read) {
            continue;
        }
        out.push(BacklinkView {
            source_wiki_id: src.id,
            title: src.title.clone(),
            scope: src.scope.clone(),
            scope_id: src.scope_id,
            last_modified_at: src.last_modified_at,
        });
    }
    out.sort_by(|a, b| b.last_modified_at.cmp(&a.last_modified_at));
    Ok(out)
}

/// 协作会话收尾时的**变更通知**（docs/15 §7 的协作路径覆盖）。
///
/// ⚠️ 与 `fanout_task_logs` **刻意分开**：collab 的 5s 周期落库不写 operation_logs
/// （§4.2 的噪音控制，有意取舍），所以这里**只发通知、不写活动流**。
/// 由 `collab.rs` 在「最后一个编辑者离开、且本次会话版本确实前进过」时调用一次。
pub async fn notify_doc_session_end(db: &DatabaseConnection, wiki_id: Uuid, actor_id: Uuid) -> Result<(), WikiError> {
    let txn = db.begin().await?;
    let wiki = wikis::Entity::find_by_id(wiki_id).filter(wikis::Column::DeletedAt.is_null()).one(&txn).await?;
    let Some(wiki) = wiki else {
        txn.commit().await?;
        return Ok(());
    };
    // 与 fanout 同口径：只做项目级文档
    if wiki.scope != "project" {
        txn.commit().await?;
        return Ok(());
    }
    let links = task_wiki_links::Entity::find().filter(task_wiki_links::Column::WikiId.eq(wiki_id)).all(&txn).await?;
    if links.is_empty() {
        txn.commit().await?;
        return Ok(());
    }
    let task_ids: Vec<Uuid> = links.iter().map(|l| l.task_id).collect();
    notify_doc_change(&txn, actor_id, &wiki, "save", &task_ids).await?;
    txn.commit().await?;
    Ok(())
}

/// 协作节流持久化:写 wikis + wiki_crdt 两张表
pub async fn persist_ast_and_bump_version(
    db: &DatabaseConnection,
    wiki_id: Uuid,
    actor_id: Uuid,
    // 保存那一刻的 **markdown 原文**。反链解析必须用它，不能用 `content_ast` ——
    // `ast::parse_markdown` 只收 `Event::Text`，链接 href 被整个丢掉
    // （理由见迁移 `m20261009_000071_wiki_references` 的文件头）。
    markdown: &str,
    content_ast: Value,
    crdt_state: Vec<u8>,
    state_vector: Vec<u8>,
    update_count_delta: i64,
    // 当前正文的**逐行作者**（RLE，见 `blame.rs`）。与 `crdt_state` 同一时刻产出 ⇒ 始终对齐。
    // 传 `None` 表示这一轮没算（旧调用点），此时把列写成 NULL —— 读取侧按「未标注」处理，
    // **不能**保留上一次的值（正文已经变了，旧标注就是错标）。
    line_authors: Option<Value>,
) -> Result<(), WikiError> {
    let txn = db.begin().await?;
    let now = Utc::now();
    let plain_text = extract_plain_text(&content_ast);
    let search_vector = format!(" {}", plain_text).trim().to_owned();

    let current = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(&txn)
        .await?
        .ok_or(WikiError::NotFound)?;

    let new_version = current.version + 1;
    let mut active: wikis::ActiveModel = current.clone().into();
    active.content_ast = Set(Some(content_ast));
    active.search_vector = Set(Some(search_vector));
    active.version = Set(new_version);
    active.last_modified_by = Set(Some(actor_id));
    active.last_modified_at = Set(now);
    active.update(&txn).await?;

    let update_count_expr: SimpleExpr = Expr::col(wiki_crdt::Column::UpdateCount).add(update_count_delta);
    wiki_crdt::Entity::update_many()
        .col_expr(wiki_crdt::Column::CrdtState, Expr::value(crdt_state))
        .col_expr(wiki_crdt::Column::StateVector, Expr::value(state_vector))
        .col_expr(wiki_crdt::Column::UpdateCount, update_count_expr)
        .col_expr(wiki_crdt::Column::LineAuthors, Expr::value(line_authors))
        .col_expr(wiki_crdt::Column::UpdatedAt, Expr::value(now))
        .filter(wiki_crdt::Column::WikiId.eq(wiki_id))
        .exec(&txn)
        .await?;

    // 反链输入侧：协作路径同样要重建（前端在协作在线时**不走 REST**，只有这里能更新）
    let newly_mentioned = refresh_references(&txn, wiki_id, markdown).await?;

    txn.commit().await?;
    // ⚠️ 提交之后再发通知（理由同 `update_content`）。`current` 是**更新前**那一行，
    //    但标题不会被本函数改，所以文案是准的。
    let _ = notify_doc_mention(db, actor_id, &current, &newly_mentioned).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ensure_leading_title, extract_references};

    #[test]
    fn ensure_leading_title_prepends_for_empty_body() {
        assert_eq!(ensure_leading_title("", "团队周报"), "# 团队周报\n");
        assert_eq!(ensure_leading_title("   \n", "团队周报"), "# 团队周报\n");
    }

    #[test]
    fn ensure_leading_title_prepends_for_plain_body() {
        assert_eq!(ensure_leading_title("## 本周进展\n\n* 联调", "团队周报"), "# 团队周报\n\n## 本周进展\n\n* 联调");
    }

    #[test]
    fn ensure_leading_title_keeps_existing_same_heading() {
        let src = "# 团队周报\n\n本周完成了 Wiki 模块。";
        assert_eq!(ensure_leading_title(src, "团队周报"), src);
        // 首行前有空行也算已经带了标题,不重复补
        let src2 = "\n# 团队周报\n\n正文";
        assert_eq!(ensure_leading_title(src2, "团队周报"), src2);
    }

    #[test]
    fn ensure_leading_title_prepends_when_heading_differs() {
        assert_eq!(ensure_leading_title("# 旧标题\n\n正文", "新标题"), "# 新标题\n\n# 旧标题\n\n正文");
    }

    #[test]
    fn ensure_leading_title_noop_for_blank_title() {
        assert_eq!(ensure_leading_title("正文", "  "), "正文");
        assert_eq!(ensure_leading_title("", ""), "");
    }

    // ---------- extract_references：反链的解析口（纯函数，能单测） ----------

    const WIKI_A: &str = "3f2504e0-4f89-11d3-9a0c-0305e82c3301";

    #[test]
    fn extract_references_picks_wiki_links_and_task_links() {
        let md = format!("见 [接口约定](/wiki/{WIKI_A}) 与 [ALT6-12 问卷创建](/tasks/ALT6-12)。");
        let refs = extract_references(&md);
        assert_eq!(refs.len(), 2, "应各抽到一条，实际 {}", refs.len());
        assert_eq!(refs[0].kind, "wiki");
        assert_eq!(refs[0].target_id.unwrap().to_string(), WIKI_A);
        assert!(refs[0].target_key.is_none());
        assert_eq!(refs[1].kind, "task");
        assert_eq!(refs[1].target_key.as_deref(), Some("ALT6-12"));
        assert!(refs[1].target_id.is_none());
    }

    #[test]
    fn extract_references_ignores_bare_task_keys() {
        // ⚠️⚠️ 2026-10-09 改口径（用户明确「引用任务只认链接格式」）：正文里**裸写** key
        //    （`ALT6-12`、`COVID-19`）**不算引用**、不落 `wiki_references`。
        //    旧口径扫裸文本 ⇒ `COVID-19` 也会落一行（读侧精确匹配、显示不出来，但脏）。
        let md = "见 ALT6-12，还有 COVID-19 与 UTF-8，以及 RELEBA4E67B-2。";
        let refs = extract_references(md);
        assert!(refs.is_empty(), "裸文本 key 不该算引用，实际 {refs:?}");
    }

    #[test]
    fn extract_references_skips_code_blocks_and_inline_code() {
        // 围栏里的、行内代码里的都不算 —— 与编辑器 chip 跳过 `code` mark 同一口径
        let md = "```\n[a](/tasks/ALT6-12)\n```\n\n行内 `[b](/tasks/ALT6-13)` 也不算。\n\n真引用：[c](/tasks/ALT6-14)\n";
        let refs = extract_references(md);
        assert_eq!(refs.len(), 1, "只应留下 ALT6-14，实际 {refs:?}");
        assert_eq!(refs[0].target_key.as_deref(), Some("ALT6-14"));
    }

    #[test]
    fn extract_references_ignores_public_share_links_and_non_uuid() {
        // `/p/<id>` 是**公开分享**地址，不是站内互链；`/wiki/中文` 不能 panic
        let md = format!("[a](/p/{WIKI_A}) [b](/wiki/中文文档) [c](/wiki/{WIKI_A})");
        let refs = extract_references(&md);
        assert_eq!(refs.len(), 1, "只有第三条是站内互链");
        assert_eq!(refs[0].target_id.unwrap().to_string(), WIKI_A);
    }

    #[test]
    fn extract_references_picks_user_mentions() {
        // @人 的形状与前端 `insertMention` 写入的一致；行内代码里的不算（与 chip 跳过 `code` 同口径）
        let user = "01a0c382-52ee-7f81-b6d0-baf6698ea19f";
        let md = format!("请 [@鲍磊](/users/{user}) 看一下，`[@某人](/users/{user})` 是代码里的例子。");
        let refs = extract_references(&md);
        assert_eq!(refs.len(), 1, "行内代码里的 @人 不算，实际 {}", refs.len());
        assert_eq!(refs[0].kind, "user");
        assert_eq!(refs[0].target_id.unwrap().to_string(), user);
        assert!(refs[0].target_key.is_none());
    }

    #[test]
    fn extract_references_accepts_long_project_keys() {
        // ⚠️ 前缀上限是 **32**（= `normalize_project_key` 的 `key.len() > 32`），**不是 10**。
        //    这里曾写死 10 ⇒ 11 位以上的项目 key 在「正文提到」里**静默丢失**
        //    （2026-10-09 用户实测：`RELEBA4E67B-2` 一条都记不上）。
        // ⚠️ 链接格式**允许前缀含短横线**（`project_key` 允许 `-`）⇒ `MY-PROJ-12` 认得全。
        let md = "[a](/tasks/RELEBA4E67B-2) [b](/tasks/ABCDEFGHIJKLMNOPQRSTUVWXYZ123456-7) [c](/tasks/MY-PROJ-12)";
        let refs = extract_references(md);
        let keys: Vec<_> = refs.iter().map(|r| r.target_key.clone()).collect();
        assert_eq!(
            keys,
            vec![Some("RELEBA4E67B-2".to_owned()), Some("ABCDEFGHIJKLMNOPQRSTUVWXYZ123456-7".to_owned()), Some("MY-PROJ-12".to_owned()),]
        );
    }

    #[test]
    fn extract_references_dedups_task_links_and_rejects_malformed() {
        // 同一个 key 引用多次只留一条；形状不对的链接目标（结尾不是 `-数字`）不算；
        // 小写 `/tasks/alt6-13` 归一成大写（与前端 `taskLinkKeysInDoc` 的 `.toUpperCase()` 同口径）。
        let md = "[a](/tasks/ALT6-12) [b](/tasks/ALT6-12) [c](/tasks/not-a-key) [d](/tasks/ALT6) [e](/tasks/alt6-13)";
        let refs = extract_references(md);
        let keys: Vec<_> = refs.iter().map(|r| r.target_key.clone()).collect();
        assert_eq!(keys, vec![Some("ALT6-12".to_owned()), Some("ALT6-13".to_owned())], "重复只留一条、形状不对的丢掉，实际 {keys:?}");
    }
}
