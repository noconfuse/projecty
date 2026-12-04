//! 邀请链接：登录成员生成，拿到链接的人可以
//! ① 在公开页自助注册并加入部门，或 ② 已登录时用已有账号接受邀请加入部门。
//!
//! 有效性由三件事共同决定：未吊销、未过期、名额未用完（`use_count < max_uses`）。
//! 名额默认 1（一次性），批量入职可在创建时显式开到上限；名额的占用是**原子**的
//! （`UPDATE ... WHERE use_count < max_uses`），并发注册同一链接不会超发。
//!
//! 安全口径：
//! - 管理端点（创建/列表/吊销）用 `CurrentUser`（Bearer JWT 或 API Key）——
//!   生成/查看/吊销邀请链接只是「发一个加入链接」，与「创建成员」不同，
//!   普通成员本来就能生成自己部门的邀请；API Key（MCP）是同一能力换入口，不放大权限；
//! - 普通成员只能看到/吊销自己创建的链接，超管可见/可吊销全部；
//! - token 无效/已吊销/已过期/名额已满对公开端点（resolve/register）统一 404
//!   「邀请链接已失效或不存在」，不区分具体原因，防止探测哪些 token 存在；
//!   已登录的接受端点（accept）可以给出具体原因，因为调用方已经证明了自己的身份；
//! - 创建与消费都写审计：`invite_created` 记谁发的、发给哪个部门、几个名额；
//!   `invite_consumed` 记谁用掉的，解决「查不出是谁邀进来的」这一追溯缺口。

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use projecty_entity::{departments, invite_links, user_departments, users};
use rand::{TryRngCore, rngs::OsRng};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder, Set,
    Statement, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::Config;
use crate::domain::permissions::SystemRole;
use crate::http::extractors::{CurrentUser, RequestSource, UserType};
use crate::modules::audit::writer::{self, AuditLogParams};
use crate::modules::auth::service::{self, AuthSession};

/// 邀请链接有效期：固定 7 天（产品约定，不做成配置项）。
const INVITE_TTL_DAYS: i64 = 7;
/// 单条链接的名额上限。批量入职够用，又不至于把一条链接变成长期开号通道。
const INVITE_MAX_USES_CAP: i32 = 50;

#[derive(Debug, thiserror::Error)]
pub enum InviteError {
    #[error("没有权限操作生成邀请链接")]
    Forbidden,
    #[error("邀请链接不存在")]
    NotFound,
    /// 公开端点的统一 404：不区分「不存在 / 已吊销 / 已过期 / 名额已满」，防 token 探测。
    #[error("邀请链接已失效或不存在")]
    InvalidLink,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("当前操作不允许：{0}")]
    Conflict(String),
    #[error("数据库错误：{0}")]
    Database(#[from] DbErr),
    #[error("认证服务错误：{0}")]
    Auth(#[from] service::AuthError),
}

#[derive(Debug, Serialize)]
pub struct InviteView {
    pub id: Uuid,
    pub token: String,
    pub label: Option<String>,
    pub department_id: Uuid,
    pub department_name: String,
    pub created_by: Uuid,
    pub created_by_name: String,
    pub expires_at: DateTime<Utc>,
    pub max_uses: i32,
    pub use_count: i32,
    pub consumed_at: Option<DateTime<Utc>>,
    pub last_consumed_by_name: Option<String>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct InviteListResponse {
    pub items: Vec<InviteView>,
}

/// 公开解析结果：只暴露展示所需的最小信息（label / 邀请人姓名 / 有效期 / 部门名 / 剩余名额），
/// 不回显 token 本身，也不暴露 created_by 等内部字段。
#[derive(Debug, Serialize)]
pub struct ResolveView {
    pub label: Option<String>,
    pub inviter_name: String,
    pub department_name: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub remaining_uses: i32,
}

#[derive(Debug, Deserialize)]
pub struct CreateInviteRequest {
    pub label: Option<String>,
    /// 邀请加入的部门 ID（必填）。
    pub department_id: Uuid,
    /// 名额，默认 1；范围 1–50。
    pub max_uses: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct ResolveQuery {
    pub token: String,
}

#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub token: String,
    pub account: String,
    pub display_name: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct AcceptRequest {
    pub token: String,
}

/// 已登录用户接受邀请的结果。`already_member` 为真时不占用名额。
#[derive(Debug, Serialize)]
pub struct AcceptView {
    pub department_id: Uuid,
    pub department_name: String,
    pub inviter_name: String,
    pub already_member: bool,
}

/// 生成邀请 token：32 字节密码学安全随机数 → URL-safe base64（无 padding，43 字符），
/// 可直接拼进注册页 URL；碰撞由 token 列唯一约束兜底（概率可忽略）。
fn generate_token() -> String {
    use base64::Engine;
    let mut bytes = [0u8; 32];
    OsRng.try_fill_bytes(&mut bytes).expect("OsRng should never fail");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// token 有效性判定：未吊销、未过期、名额未用完。resolve / register / accept 共用这一份，
/// 三处口径绝不能漂移（能解析却不能注册，或反过来，都是 bug）。
fn is_usable(invite: &invite_links::Model, now: DateTime<Utc>) -> bool {
    invite.revoked_at.is_none() && invite.expires_at > now && invite.use_count < invite.max_uses
}

async fn find_usable<C: ConnectionTrait>(conn: &C, token: &str) -> Result<invite_links::Model, InviteError> {
    let now = Utc::now();
    invite_links::Entity::find()
        .filter(invite_links::Column::Token.eq(token.trim()))
        .one(conn)
        .await?
        .filter(|invite| is_usable(invite, now))
        .ok_or(InviteError::InvalidLink)
}

/// 原子占一个名额：条件写进 UPDATE，并发下只有一个请求能从 count 走到 count+1。
/// 返回 false 表示名额已满/已吊销/已过期（调用方按失效处理）。
async fn claim_slot<C: ConnectionTrait>(conn: &C, invite_id: Uuid, user_id: Uuid) -> Result<bool, InviteError> {
    let result = conn
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE invite_links \
             SET use_count = use_count + 1, \
                 consumed_at = CASE WHEN use_count + 1 >= max_uses THEN NOW() ELSE consumed_at END, \
                 last_consumed_by = $2 \
             WHERE id = $1 AND use_count < max_uses AND revoked_at IS NULL AND expires_at > NOW()",
            [invite_id.into(), user_id.into()],
        ))
        .await?;
    Ok(result.rows_affected() == 1)
}

fn normalize_label(raw: Option<&str>) -> Result<Option<String>, InviteError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let label = raw.trim().to_owned();
    if label.is_empty() {
        return Ok(None);
    }
    if label.chars().count() > 80 {
        return Err(InviteError::InvalidInput("备注不能为空且不超过 80 个字符".to_owned()));
    }
    Ok(Some(label))
}

/// 名额归一：缺省 1；显式传 0 或负数、超过上限一律拒绝，不做静默截断
/// （截断会让「我明明填了 100」和实际生效的 50 产生认知差）。
fn normalize_max_uses(raw: Option<i32>) -> Result<i32, InviteError> {
    let max_uses = raw.unwrap_or(1);
    if !(1..=INVITE_MAX_USES_CAP).contains(&max_uses) {
        return Err(InviteError::InvalidInput(format!("名额需在 1-{INVITE_MAX_USES_CAP} 之间")));
    }
    Ok(max_uses)
}

// 以下三条校验与 users/service.rs 的规则、文案保持一致 —— 邀请注册建的是同一种账号，
// 两套口径漂移会让「管理员建号」和「自助注册」出现不同的错误提示。
// users 模块那几个是私有函数，这里照搬一份而不改动原模块。

fn normalize_account(raw: &str) -> Result<String, InviteError> {
    let account = raw.trim().to_owned();
    let length = account.chars().count();
    if !(2..=64).contains(&length) {
        return Err(InviteError::InvalidInput("账号长度需在 2-64 个字符之间".to_owned()));
    }
    Ok(account)
}

fn normalize_display_name(raw: &str) -> Result<String, InviteError> {
    let display_name = raw.trim().to_owned();
    if display_name.is_empty() || display_name.chars().count() > 80 {
        return Err(InviteError::InvalidInput("姓名不能为空且不超过 80 个字符".to_owned()));
    }
    Ok(display_name)
}

fn validate_password(raw: &str) -> Result<(), InviteError> {
    let length = raw.chars().count();
    if !(8..=128).contains(&length) {
        return Err(InviteError::InvalidInput("密码长度需在 8-128 个字符之间".to_owned()));
    }
    Ok(())
}

fn map_unique_account(error: DbErr) -> InviteError {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("account") || text.contains("users_account_key") {
        InviteError::Conflict("账号已存在，请登录后打开这条链接加入".to_owned())
    } else {
        InviteError::Database(error)
    }
}

/// 联表补创建者姓名、部门名、最后使用者姓名：批量查一次 users 和 departments，避免 N+1。
async fn attach_creator_names(db: &DatabaseConnection, models: Vec<invite_links::Model>) -> Result<Vec<InviteView>, InviteError> {
    if models.is_empty() {
        return Ok(vec![]);
    }
    let mut user_ids: Vec<Uuid> = models.iter().map(|model| model.created_by).collect();
    user_ids.extend(models.iter().filter_map(|model| model.last_consumed_by));
    user_ids.sort_unstable();
    user_ids.dedup();
    let names: HashMap<Uuid, String> = users::Entity::find()
        .filter(users::Column::Id.is_in(user_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|user| (user.id, user.display_name))
        .collect();

    // department_id 是 NOT NULL（ON DELETE CASCADE 保证部门存在时 invite 才存在），
    // 但 invite 里的 department_id 仍然需要查 name（只有 id）。
    let mut dept_ids: Vec<Uuid> = models.iter().map(|m| m.department_id).collect();
    dept_ids.sort_unstable();
    dept_ids.dedup();
    let dept_names: HashMap<Uuid, String> = departments::Entity::find()
        .filter(departments::Column::Id.is_in(dept_ids))
        .filter(departments::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect();

    Ok(models
        .into_iter()
        .map(|model| InviteView {
            id: model.id,
            token: model.token,
            label: model.label,
            department_id: model.department_id,
            // CASCADE 保证 name 一定能拿到；万一被软删了，fallback 成空串。
            department_name: dept_names.get(&model.department_id).cloned().unwrap_or_default(),
            created_by: model.created_by,
            created_by_name: names.get(&model.created_by).cloned().unwrap_or_default(),
            expires_at: model.expires_at,
            max_uses: model.max_uses,
            use_count: model.use_count,
            consumed_at: model.consumed_at,
            last_consumed_by_name: model.last_consumed_by.and_then(|id| names.get(&id).cloned()),
            revoked_at: model.revoked_at,
            created_at: model.created_at,
        })
        .collect())
}

pub async fn create_invite(db: &DatabaseConnection, actor: &CurrentUser, request: CreateInviteRequest) -> Result<InviteView, InviteError> {
    let label = normalize_label(request.label.as_deref())?;
    let max_uses = normalize_max_uses(request.max_uses)?;
    let department_id = request.department_id;

    // 权限校验：邀请人必须有权往这个部门拉人。
    // 规则：超管 → 任意部门；普通成员 → 只能邀自己所属的部门。
    let dept = departments::Entity::find_by_id(department_id)
        .filter(departments::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or_else(|| InviteError::InvalidInput("邀请的部门不存在或已删除".to_owned()))?;

    if !actor.system_role.is_super_admin() {
        let belongs = user_departments::Entity::find()
            .filter(user_departments::Column::UserId.eq(actor.user_id))
            .filter(user_departments::Column::DepartmentId.eq(department_id))
            .filter(user_departments::Column::RevokedAt.is_null())
            .one(db)
            .await?;
        if belongs.is_none() {
            return Err(InviteError::Forbidden);
        }
    }

    let now = Utc::now();
    let txn = db.begin().await?;
    let model = invite_links::ActiveModel {
        id: Set(Uuid::now_v7()),
        token: Set(generate_token()),
        label: Set(label.clone()),
        department_id: Set(department_id),
        created_by: Set(actor.user_id),
        expires_at: Set(now + Duration::days(INVITE_TTL_DAYS)),
        max_uses: Set(max_uses),
        use_count: Set(0),
        consumed_at: Set(None),
        last_consumed_by: Set(None),
        revoked_at: Set(None),
        created_at: Set(now),
    }
    .insert(&txn)
    .await?;

    writer::insert(
        &txn,
        actor,
        AuditLogParams {
            module: "invites",
            action: "invite_created".to_owned(),
            project_id: None,
            task_id: None,
            target_type: "invite_link".to_owned(),
            target_id: Some(model.id),
            summary: format!("生成邀请链接（{}，名额 {}）", dept.name, max_uses),
            diff: Some(serde_json::json!({
                "department_id": department_id,
                "department_name": dept.name,
                "label": label,
                "max_uses": max_uses,
                "expires_at": model.expires_at,
            })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    txn.commit().await?;

    Ok(attach_creator_names(db, vec![model]).await?.pop().expect("single invite view"))
}

pub async fn list_invites(db: &DatabaseConnection, actor: &CurrentUser) -> Result<InviteListResponse, InviteError> {
    let mut statement = invite_links::Entity::find().order_by_desc(invite_links::Column::CreatedAt).order_by_desc(invite_links::Column::Id);
    // 普通成员只看得到自己创建的链接（不能借列表窥探别人建过哪些），超管看全部。
    if !actor.system_role.is_super_admin() {
        statement = statement.filter(invite_links::Column::CreatedBy.eq(actor.user_id));
    }
    let models = statement.all(db).await?;
    Ok(InviteListResponse {
        items: attach_creator_names(db, models).await?,
    })
}

/// 吊销：创建者本人或超管；幂等 —— 已吊销再调不报错，直接返回现状。
pub async fn revoke_invite(db: &DatabaseConnection, actor: &CurrentUser, invite_id: Uuid) -> Result<InviteView, InviteError> {
    let invite = invite_links::Entity::find_by_id(invite_id).one(db).await?.ok_or(InviteError::NotFound)?;
    if !actor.system_role.is_super_admin() && invite.created_by != actor.user_id {
        return Err(InviteError::Forbidden);
    }
    if invite.revoked_at.is_none() {
        let mut active: invite_links::ActiveModel = invite.into();
        active.revoked_at = Set(Some(Utc::now()));
        active.update(db).await?;
    }
    let model = invite_links::Entity::find_by_id(invite_id).one(db).await?.ok_or(InviteError::NotFound)?;
    Ok(attach_creator_names(db, vec![model]).await?.pop().expect("single invite view"))
}

/// 公开解析：注册页加载时确认链接有效并展示邀请人 + 部门 + 剩余名额。
pub async fn resolve_invite(db: &DatabaseConnection, token: &str) -> Result<ResolveView, InviteError> {
    let invite = find_usable(db, token).await?;
    let inviter_name = users::Entity::find_by_id(invite.created_by).one(db).await?.map(|user| user.display_name).unwrap_or_default();
    // department_id 是 NOT NULL + ON DELETE CASCADE → 只要 invite 存在，部门一定存在。
    let department_name = departments::Entity::find_by_id(invite.department_id)
        .filter(departments::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .map(|d| d.name);
    Ok(ResolveView {
        label: invite.label,
        inviter_name,
        department_name,
        expires_at: invite.expires_at,
        remaining_uses: std::cmp::Ord::max(invite.max_uses - invite.use_count, 0),
    })
}

/// 公开注册：校验 token → 校验字段 → 建号 → 占名额 → 加入部门 → 审计 → 签发会话，
/// 一个事务同生共死。名额先占后建号的好处：抢不到名额时用户不会被建出来（否则会留下
/// 一个登录得进、但不在任何部门的孤儿账号）。
pub async fn register_with_invite(db: &DatabaseConnection, config: &Config, request: RegisterRequest) -> Result<AuthSession, InviteError> {
    let now = Utc::now();
    let txn = db.begin().await?;

    // token 先验：无效链接一律 404，不给字段校验结果（避免借错误差异探测 token 是否存在）。
    let invite = find_usable(&txn, &request.token).await?;

    let account = normalize_account(&request.account)?;
    let display_name = normalize_display_name(&request.display_name)?;
    validate_password(&request.password)?;
    let password_hash = service::hash_password(&request.password).map_err(|_| InviteError::InvalidInput("密码处理失败".to_owned()))?;

    // 不走 users::service::create_user：邀请注册是**本人自设密码**（不是别人代设的初始密码），
    // must_change_password 必须是 false；角色/类型固定 user/human，链接不接受角色输入。
    let user = users::ActiveModel {
        id: Set(Uuid::now_v7()),
        account: Set(account.clone()),
        password_hash: Set(password_hash),
        display_name: Set(display_name),
        email: Set(None),
        system_role: Set("user".to_owned()),
        user_type: Set("human".to_owned()),
        is_active: Set(true),
        must_change_password: Set(false),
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

    // 原子占名额；抢不到就整体回滚，刚建的账号一起消失。
    if !claim_slot(&txn, invite.id, user.id).await? {
        return Err(InviteError::InvalidLink);
    }

    // 邀请链接绑定了部门 → 注册后自动加入（事务内保证同生共死）。
    // NOT NULL + ON DELETE CASCADE 保证 department_id 指向的部门一定存在且有效。
    let department_name = departments::Entity::find_by_id(invite.department_id)
        .filter(departments::Column::DeletedAt.is_null())
        .one(&txn)
        .await?
        .map(|d| d.name)
        .unwrap_or_default();
    user_departments::ActiveModel {
        user_id: Set(user.id),
        department_id: Set(invite.department_id),
        joined_at: Set(now),
        revoked_at: Set(None),
    }
    .insert(&txn)
    .await?;

    // 消费者是刚建出来的用户本人：用他的身份写审计，后端一眼能看出「是谁进来的」。
    let consumer = CurrentUser {
        user_id: user.id,
        account,
        system_role: SystemRole::User,
        user_type: UserType::Human,
        api_key_id: None,
        api_key_require_approval: false,
        request_source: RequestSource::Web,
        audit_ctx: None,
    };
    write_consumed_audit(&txn, &consumer, &invite, &department_name, "注册加入").await?;

    // 注册成功即登录：与 /auth/login 同一条签发路径；update_login=true 顺带记录 last_login_at。
    let session = service::issue_session(&txn, config, &user, SystemRole::User, true).await?;
    txn.commit().await?;
    Ok(session)
}

/// 已登录用户接受邀请：把当前账号加入链接绑定的部门，不新建账号。
///
/// 这条路径解决「老成员拿到链接却只能看到『账号已存在』」的死角：
/// 调岗、跨部门协作、外部已有账号的人，都可以直接用现有身份进来。
/// 已经在部门里时不占名额（名额是给「新人」的，不该被重复点击消耗掉）。
pub async fn accept_invite(db: &DatabaseConnection, actor: &CurrentUser, token: &str) -> Result<AcceptView, InviteError> {
    let now = Utc::now();
    let txn = db.begin().await?;

    // 先按 token 找记录（不判有效性），再判成员关系：
    // 一次性链接被自己用掉后再点一次，应该得到「你已在该部门」，而不是「链接已失效」。
    // 这里不泄露额外信息——拿到 token 的人本来就持有这条链接。
    let invite = invite_links::Entity::find()
        .filter(invite_links::Column::Token.eq(token.trim()))
        .one(&txn)
        .await?
        .ok_or(InviteError::InvalidLink)?;

    let inviter_name = users::Entity::find_by_id(invite.created_by)
        .one(&txn)
        .await?
        .map(|user| user.display_name)
        .unwrap_or_default();
    let department_name = departments::Entity::find_by_id(invite.department_id)
        .filter(departments::Column::DeletedAt.is_null())
        .one(&txn)
        .await?
        .map(|d| d.name)
        .unwrap_or_default();

    let existing = user_departments::Entity::find()
        .filter(user_departments::Column::UserId.eq(actor.user_id))
        .filter(user_departments::Column::DepartmentId.eq(invite.department_id))
        .filter(user_departments::Column::RevokedAt.is_null())
        .one(&txn)
        .await?;

    if existing.is_some() {
        txn.commit().await?;
        return Ok(AcceptView {
            department_id: invite.department_id,
            department_name,
            inviter_name,
            already_member: true,
        });
    }

    if !is_usable(&invite, now) {
        return Err(InviteError::InvalidLink);
    }
    if !claim_slot(&txn, invite.id, actor.user_id).await? {
        return Err(InviteError::InvalidLink);
    }

    user_departments::ActiveModel {
        user_id: Set(actor.user_id),
        department_id: Set(invite.department_id),
        joined_at: Set(now),
        revoked_at: Set(None),
    }
    .insert(&txn)
    .await?;

    write_consumed_audit(&txn, actor, &invite, &department_name, "已有账号加入").await?;
    txn.commit().await?;

    Ok(AcceptView {
        department_id: invite.department_id,
        department_name,
        inviter_name,
        already_member: false,
    })
}

async fn write_consumed_audit<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    consumer: &CurrentUser,
    invite: &invite_links::Model,
    department_name: &str,
    how: &str,
) -> Result<(), InviteError> {
    writer::insert(
        conn,
        consumer,
        AuditLogParams {
            module: "invites",
            action: "invite_consumed".to_owned(),
            project_id: None,
            task_id: None,
            target_type: "invite_link".to_owned(),
            target_id: Some(invite.id),
            summary: format!("通过邀请链接{how}：{department_name}"),
            diff: Some(serde_json::json!({
                "invite_id": invite.id,
                "department_id": invite.department_id,
                "department_name": department_name,
                "label": invite.label,
                "how": how,
            })),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{INVITE_MAX_USES_CAP, INVITE_TTL_DAYS, generate_token, is_usable, normalize_max_uses};
    use chrono::{Duration, Utc};
    use projecty_entity::invite_links;
    use uuid::Uuid;

    fn invite(revoked_at: Option<chrono::DateTime<Utc>>, expires_at: chrono::DateTime<Utc>, max_uses: i32, use_count: i32) -> invite_links::Model {
        invite_links::Model {
            id: Uuid::now_v7(),
            token: "test-token".to_owned(),
            label: None,
            department_id: Uuid::now_v7(),
            created_by: Uuid::now_v7(),
            expires_at,
            max_uses,
            use_count,
            consumed_at: None,
            last_consumed_by: None,
            revoked_at,
            created_at: Utc::now(),
        }
    }

    /// 7 天有效期是产品约定，钉住防止被顺手改长。
    #[test]
    fn invite_ttl_is_seven_days() {
        assert_eq!(INVITE_TTL_DAYS, 7);
    }

    /// token 必须是 URL-safe（能直接拼进注册页 query），且每次生成都不同。
    #[test]
    fn generated_tokens_are_url_safe_and_unique() {
        let first = generate_token();
        let second = generate_token();
        assert_ne!(first, second, "两次生成的 token 不能相同");
        for token in [&first, &second] {
            // 32 字节 → base64 无 padding 43 字符；字符集只含 A-Za-z0-9-_
            assert_eq!(token.chars().count(), 43, "token 长度应为 43：{token}");
            assert!(token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'), "token 含非 URL-safe 字符：{token}");
        }
    }

    /// 有效性判定四态：正常可用；已吊销不可用；已过期不可用；名额用完不可用。
    #[test]
    fn usable_requires_not_revoked_not_expired_and_has_quota() {
        let now = Utc::now();
        let future = now + Duration::days(INVITE_TTL_DAYS);

        assert!(is_usable(&invite(None, future, 1, 0), now), "未吊销未过期且有名额应可用");
        assert!(!is_usable(&invite(Some(now - Duration::hours(1)), future, 1, 0), now), "已吊销不可用");
        assert!(!is_usable(&invite(None, now - Duration::seconds(1), 1, 0), now), "已过期不可用");
        assert!(!is_usable(&invite(None, now, 1, 0), now), "到期瞬间即不可用");
        assert!(!is_usable(&invite(None, future, 1, 1), now), "一次性链接用掉即失效");
        assert!(is_usable(&invite(None, future, 3, 2), now), "多名额链接在剩余名额内可用");
        assert!(!is_usable(&invite(None, future, 3, 3), now), "名额用完不可用");
    }

    /// 名额缺省为 1；越界显式报错，不静默截断。
    #[test]
    fn max_uses_defaults_to_one_and_rejects_out_of_range() {
        assert_eq!(normalize_max_uses(None).unwrap(), 1);
        assert_eq!(normalize_max_uses(Some(1)).unwrap(), 1);
        assert_eq!(normalize_max_uses(Some(INVITE_MAX_USES_CAP)).unwrap(), INVITE_MAX_USES_CAP);
        assert!(normalize_max_uses(Some(0)).is_err());
        assert!(normalize_max_uses(Some(-1)).is_err());
        assert!(normalize_max_uses(Some(INVITE_MAX_USES_CAP + 1)).is_err());
    }
}
