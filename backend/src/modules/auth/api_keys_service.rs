//! API Key 管理：生成、验证、吊销 Agent/脚本用的长期凭证。

use aes_gcm::{
    Aes256Gcm,
    aead::{Aead, Key, KeyInit, Nonce},
};
use base64::Engine;
use chrono::{DateTime, Utc};
use projecty_entity::{api_keys, users};
use rand::{TryRngCore, rngs::OsRng};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::http::extractors::CurrentUser;

#[derive(Debug, thiserror::Error)]
pub enum ApiKeyError {
    #[error("API Key 不存在")]
    NotFound,
    #[error("没有权限操作该 API Key")]
    Forbidden,
    #[error("API Key 已过期")]
    Expired,
    #[error("账户已停用")]
    InactiveUser,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] DbErr),
}

#[derive(Debug, Serialize)]
pub struct ApiKeyView {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    /// 该 Key 能否回显明文（存了可逆加密的 `key_enc` 才能回显）。
    pub can_reveal: bool,
    /// L2：开启后，该 Key 发起的「高危变更」先挂 pending_change 审批单，不直接落库。
    /// 仅供无人值守场景；web 端会话（JWT）不受此开关影响。
    pub require_approval_for_high_risk: bool,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct CreatedApiKey {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub key: String,
    pub require_approval_for_high_risk: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct CreateApiKeyRequest {
    pub name: String,
    /// 可选过期时间，Unix 时间戳（秒）；不传则永不过期
    pub expires_at: Option<i64>,
    /// L2：创建时是否开启「高危变更需审批」（默认 false）。
    pub require_approval_for_high_risk: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct SetRequireApprovalRequest {
    pub enabled: bool,
}

/// Key 是 32 字节 CSPRNG 随机串（约 256 位熵），不是人脑密码：Argon2 的内存硬抗爆破
/// 在这里没有任何防护收益，却让每个 MCP/OpenAPI 请求多烧几十 ms CPU + 数十 MB 内存。
/// 改用 SHA-256 + 常量时间比较；人类密码仍走 `auth/service.rs` 的 Argon2，互不影响。
fn hash_key(plain: &str) -> String {
    let digest = Sha256::digest(plain.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// 生成 API Key 明文 + SHA-256 hash + prefix。
pub fn generate_key() -> (String, String, String) {
    use base64::Engine;
    let mut bytes = [0u8; 32];
    OsRng.try_fill_bytes(&mut bytes).expect("OsRng should never fail");
    let plain = format!("proj_{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes));
    let prefix: String = plain.chars().take(16).collect();
    let hash = hash_key(&plain);
    (plain, hash, prefix)
}

/// 常量时间比较，避免逐字节提前返回带来的时序侧信道。
pub fn verify_key_hash(plain: &str, hash: &str) -> bool {
    let expected = hash_key(plain);
    expected.as_bytes().ct_eq(hash.as_bytes()).into()
}

// ── 明文可逆加密（仅用于「本人回显」；验证仍走上面的 SHA-256 hash） ──────────

/// AES-256-GCM 密钥：由 `JWT_SECRET` 派生（SHA-256 得 32 字节）。
///
/// ⚠️ 轮换 `JWT_SECRET` 会导致存量 `key_enc` 解不开 —— 那时只能删旧 Key 重建。
/// 返回 `None` = 环境里没有 `JWT_SECRET`（创建时拿不到就退化成旧行为：不存密文、
/// 不能回显，**创建流程绝不因加密失败而失败**）。
fn enc_key() -> Option<Key<Aes256Gcm>> {
    let secret = std::env::var("JWT_SECRET").ok()?;
    if secret.is_empty() {
        return None;
    }
    let digest = sha2::Sha256::digest(secret.as_bytes());
    Some(*Key::<Aes256Gcm>::from_slice(&digest))
}

/// 加密明文 → `base64(nonce || ciphertext)`（12 字节随机 nonce 前置）。
/// 失败返回 `None`：调用方（创建）应**降级**成不加密，而不是让建 Key 失败。
fn encrypt_key_plain(plain: &str) -> Option<String> {
    let key = enc_key()?;
    let cipher = Aes256Gcm::new(&key);
    let mut nonce_bytes = [0u8; 12];
    OsRng.try_fill_bytes(&mut nonce_bytes).ok()?;
    let ct = cipher.encrypt(Nonce::<Aes256Gcm>::from_slice(&nonce_bytes), plain.as_bytes()).ok()?;
    let mut buf = Vec::with_capacity(12 + ct.len());
    buf.extend_from_slice(&nonce_bytes);
    buf.extend_from_slice(&ct);
    Some(base64::engine::general_purpose::STANDARD.encode(&buf))
}

/// 解密回显明文。失败给出人话（尤其是「JWT_SECRET 变了」这种根因）。
pub fn decrypt_key_plain(enc: &str) -> anyhow::Result<String> {
    let key = enc_key().ok_or_else(|| anyhow::anyhow!("服务端没有 JWT_SECRET，无法解密 API Key 明文"))?;
    let raw = base64::engine::general_purpose::STANDARD.decode(enc).map_err(|_| anyhow::anyhow!("API Key 密文格式损坏"))?;
    if raw.len() < 12 {
        anyhow::bail!("API Key 密文格式损坏");
    }
    let (nonce, ct) = raw.split_at(12);
    let cipher = Aes256Gcm::new(&key);
    let pt = cipher
        .decrypt(Nonce::<Aes256Gcm>::from_slice(nonce), ct)
        .map_err(|_| anyhow::anyhow!("API Key 解密失败（可能服务端 JWT_SECRET 已变更）"))?;
    String::from_utf8(pt).map_err(|_| anyhow::anyhow!("API Key 解密结果不是合法文本"))
}

/// 为当前用户创建 API Key（路由面仅有 /me/api-keys，归属即操作者本人）。
pub async fn create_api_key(db: &DatabaseConnection, actor: &CurrentUser, request: CreateApiKeyRequest) -> Result<CreatedApiKey, ApiKeyError> {
    let name = request.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(ApiKeyError::InvalidInput("名称不能为空且不超过 120 个字符".to_owned()));
    }

    let now = Utc::now();
    let expires_at = request
        .expires_at
        .map(|ts| DateTime::<Utc>::from_timestamp(ts, 0).ok_or_else(|| ApiKeyError::InvalidInput("过期时间格式不正确".to_owned())))
        .transpose()?;

    let (plain, key_hash, key_prefix) = generate_key();
    // ⚠️ 加密**失败必须降级**（`key_enc = None`）：拿不到 JWT_SECRET / 系统异常时，
    //    建 Key 仍是旧行为（创建时给一次明文），只是之后没法回显 —— 不能让加密把签发卡死。
    let key_enc = encrypt_key_plain(&plain);
    let id = Uuid::now_v7();
    let require_approval = request.require_approval_for_high_risk.unwrap_or(false);

    // 凭证签发与审计日志同事务：日志写不进去则 Key 也不落库（H13 检测的数据基础）
    let txn = db.begin().await?;
    api_keys::ActiveModel {
        id: Set(id),
        user_id: Set(actor.user_id),
        name: Set(name.clone()),
        key_prefix: Set(key_prefix.clone()),
        key_hash: Set(key_hash),
        key_enc: Set(key_enc),
        require_approval_for_high_risk: Set(require_approval),
        last_used_at: Set(None),
        expires_at: Set(expires_at),
        revoked_at: Set(None),
        revoked_by: Set(None),
        created_at: Set(now),
    }
    .insert(&txn)
    .await?;

    write_auth_log(
        &txn,
        actor,
        id,
        "api_key_created",
        format!("创建 API Key「{name}」（{key_prefix}…）"),
        json!({ "name": name, "key_prefix": key_prefix, "user_id": actor.user_id, "expires_at": expires_at, "require_approval_for_high_risk": require_approval }),
        Some(json!({ "id": id, "name": name, "key_prefix": key_prefix, "expires_at": expires_at, "require_approval_for_high_risk": require_approval })),
    )
    .await?;
    txn.commit().await?;

    Ok(CreatedApiKey {
        id,
        name,
        key_prefix,
        key: plain,
        require_approval_for_high_risk: require_approval,
        expires_at,
    })
}

/// 列出当前用户的 API Key（只返回 prefix，不返回 hash）。
pub async fn list_api_keys(db: &DatabaseConnection, actor_user_id: Uuid) -> Result<Vec<ApiKeyView>, ApiKeyError> {
    let models = api_keys::Entity::find()
        .filter(api_keys::Column::UserId.eq(actor_user_id))
        .order_by_desc(api_keys::Column::CreatedAt)
        .all(db)
        .await?;

    Ok(models
        .into_iter()
        .map(|m| ApiKeyView {
            id: m.id,
            name: m.name,
            key_prefix: m.key_prefix,
            can_reveal: m.key_enc.is_some(),
            require_approval_for_high_risk: m.require_approval_for_high_risk,
            last_used_at: m.last_used_at,
            expires_at: m.expires_at,
            revoked_at: m.revoked_at,
            created_at: m.created_at,
        })
        .collect())
}

/// 回显 API Key 明文（仅本人 / 超管；走可逆加密列，解密后返回）。
pub async fn reveal_api_key(db: &DatabaseConnection, actor: &CurrentUser, key_id: Uuid) -> Result<String, ApiKeyError> {
    let key = api_keys::Entity::find_by_id(key_id).one(db).await?.ok_or(ApiKeyError::NotFound)?;

    if !actor.system_role.is_super_admin() && key.user_id != actor.user_id {
        return Err(ApiKeyError::Forbidden);
    }

    let Some(enc) = key.key_enc else {
        return Err(ApiKeyError::InvalidInput("该 Key 创建于「明文加密」升级之前，没有可回显的明文 —— 删除后重建一把即可。".to_owned()));
    };
    decrypt_key_plain(&enc).map_err(|e| ApiKeyError::InvalidInput(e.to_string()))
}

/// 吊销 API Key。
pub async fn revoke_api_key(db: &DatabaseConnection, actor: &CurrentUser, key_id: Uuid) -> Result<(), ApiKeyError> {
    let key = api_keys::Entity::find_by_id(key_id).one(db).await?.ok_or(ApiKeyError::NotFound)?;

    if !actor.system_role.is_super_admin() && key.user_id != actor.user_id {
        return Err(ApiKeyError::Forbidden);
    }

    let now = Utc::now();
    let key_name = key.name.clone();
    let key_prefix = key.key_prefix.clone();
    let key_user_id = key.user_id;

    let txn = db.begin().await?;
    let mut active: api_keys::ActiveModel = key.into();
    active.revoked_at = Set(Some(now));
    active.revoked_by = Set(Some(actor.user_id));
    active.update(&txn).await?;

    write_auth_log(
        &txn,
        actor,
        key_id,
        "api_key_revoked",
        format!("吊销 API Key「{key_name}」（{key_prefix}…）"),
        json!({ "name": key_name, "key_prefix": key_prefix, "user_id": key_user_id }),
        None,
    )
    .await?;
    txn.commit().await?;

    Ok(())
}

/// 开关「高危变更需审批」（L2，仅影响该 Key 作为凭证的调用；web 会话不经过此闸）。
pub async fn set_require_approval(db: &DatabaseConnection, actor: &CurrentUser, key_id: Uuid, enabled: bool) -> Result<(), ApiKeyError> {
    let key = api_keys::Entity::find_by_id(key_id).one(db).await?.ok_or(ApiKeyError::NotFound)?;

    if !actor.system_role.is_super_admin() && key.user_id != actor.user_id {
        return Err(ApiKeyError::Forbidden);
    }
    if key.revoked_at.is_some() {
        return Err(ApiKeyError::InvalidInput("API Key 已吊销，无法修改配置".to_owned()));
    }
    if key.require_approval_for_high_risk == enabled {
        return Ok(());
    }

    let key_name = key.name.clone();
    let key_prefix = key.key_prefix.clone();

    let txn = db.begin().await?;
    let mut active: api_keys::ActiveModel = key.into();
    active.require_approval_for_high_risk = Set(enabled);
    active.update(&txn).await?;

    write_auth_log(
        &txn,
        actor,
        key_id,
        "api_key_require_approval_changed",
        format!("{} API Key「{key_name}」的高危变更审批", if enabled { "开启" } else { "关闭" }),
        json!({ "name": key_name, "key_prefix": key_prefix, "require_approval_for_high_risk": enabled }),
        None,
    )
    .await?;
    txn.commit().await?;

    Ok(())
}

/// 删除 API Key（仅限已吊销的：活跃 Key 必须先吊销,天然两步确认防误删;
/// 创建/吊销已写审计日志,删行不丢追溯,故硬删）。
pub async fn delete_api_key(db: &DatabaseConnection, actor: &CurrentUser, key_id: Uuid) -> Result<(), ApiKeyError> {
    let key = api_keys::Entity::find_by_id(key_id).one(db).await?.ok_or(ApiKeyError::NotFound)?;

    if !actor.system_role.is_super_admin() && key.user_id != actor.user_id {
        return Err(ApiKeyError::Forbidden);
    }
    if key.revoked_at.is_none() {
        return Err(ApiKeyError::InvalidInput("仅已吊销的 API Key 可以删除".to_owned()));
    }

    let key_name = key.name.clone();
    let key_prefix = key.key_prefix.clone();
    let key_user_id = key.user_id;

    let txn = db.begin().await?;
    api_keys::Entity::delete_by_id(key_id).exec(&txn).await?;

    write_auth_log(
        &txn,
        actor,
        key_id,
        "api_key_deleted",
        format!("删除 API Key「{key_name}」（{key_prefix}…）"),
        json!({ "name": key_name, "key_prefix": key_prefix, "user_id": key_user_id }),
        None,
    )
    .await?;
    txn.commit().await?;

    Ok(())
}

/// 写身份治理审计日志（module='auth'）。与凭证变更同事务，保证 H13 检测不漏数据。
async fn write_auth_log(
    txn: &sea_orm::DatabaseTransaction,
    actor: &CurrentUser,
    key_id: Uuid,
    action: &str,
    summary: String,
    diff: serde_json::Value,
    output_snapshot: Option<serde_json::Value>,
) -> Result<(), ApiKeyError> {
    crate::modules::audit::writer::insert(
        txn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "auth",
            action: action.to_owned(),
            project_id: None,
            task_id: None,
            target_type: "api_key".to_owned(),
            target_id: Some(key_id),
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

/// 校验通过后的整包结果。以前 `verify_api_key` 只返回 user，extractor 为了拿 key_id
/// 和 L2 审批开关又按 prefix 查了一遍 api_keys —— 现在一次查询全带回，WS 握手同源。
#[derive(Debug)]
pub struct ApiKeyAuth {
    pub user: users::Model,
    pub key_id: Uuid,
    pub require_approval_for_high_risk: bool,
}

/// 验证 API Key，一次查全用户与 Key 元信息（用于构造 CurrentUser / WS 身份）。
pub async fn verify_api_key(db: &DatabaseConnection, plain_key: &str) -> Result<ApiKeyAuth, ApiKeyError> {
    let prefix: String = plain_key.chars().take(16).collect();
    let candidates = api_keys::Entity::find()
        .filter(api_keys::Column::KeyPrefix.eq(prefix))
        .filter(api_keys::Column::RevokedAt.is_null())
        .all(db)
        .await?;

    let matched = candidates.into_iter().find(|k| verify_key_hash(plain_key, &k.key_hash)).ok_or(ApiKeyError::NotFound)?;

    if let Some(expires) = matched.expires_at
        && expires < Utc::now()
    {
        return Err(ApiKeyError::Expired);
    }

    let user = users::Entity::find_by_id(matched.user_id)
        .filter(users::Column::IsActive.eq(true))
        .filter(users::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(ApiKeyError::InactiveUser)?;

    // last_used_at 节流：工具调用密集时避免每请求一次 UPDATE 写放大；
    // 60 秒内的重复请求沿用上次时间，误差对「最近使用」这个语义无影响。
    let now = Utc::now();
    let need_touch = matched
        .last_used_at
        .map(|last| now.signed_duration_since(last) >= chrono::Duration::seconds(60))
        .unwrap_or(true);
    if need_touch {
        let mut active: api_keys::ActiveModel = matched.clone().into();
        active.last_used_at = Set(Some(now));
        let _ = active.update(db).await;
    }

    Ok(ApiKeyAuth {
        user,
        key_id: matched.id,
        require_approval_for_high_risk: matched.require_approval_for_high_risk,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_key_uses_sha256_not_argon2() {
        let (plain, hash, prefix) = generate_key();
        assert!(plain.starts_with("proj_"));
        assert_eq!(prefix, plain.chars().take(16).collect::<String>());
        // base64(32 bytes) = 44 chars；不再是 `$argon2id$...` 的 PHC 串
        assert_eq!(hash.len(), 44, "hash 应为 SHA-256 的 base64");
        assert!(!hash.starts_with("$argon2"));
        assert!(verify_key_hash(&plain, &hash));
    }

    #[test]
    fn wrong_key_and_tampered_hash_are_rejected() {
        let (plain, hash, _) = generate_key();
        assert!(!verify_key_hash(&format!("{plain}x"), &hash));
        let mut tampered = hash.clone();
        let flip = if &tampered[0..1] == "A" { "B" } else { "A" };
        tampered.replace_range(0..1, flip);
        assert!(!verify_key_hash(&plain, &tampered));
    }

    #[test]
    fn old_argon2_hash_is_not_accepted() {
        // 存量 Argon2 key 由 migration 096 清理；这里钉死「不兼容」行为，防止误加回落。
        let old = "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHQ$Y2lwaGVydGV4dA";
        assert!(!verify_key_hash("proj_any_value", old));
    }
}
