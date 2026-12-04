//! 统一审计日志写入入口 — 所有模块的 write_xxx_log 最终汇聚到这里。
//!
//! 职责:
//! 1. 集中构造 operation_logs::ActiveModel, 公共字段 (actor 相关) 自动填充
//! 2. 屏蔽 sea-orm ConnectionTrait 泛型参数, 调用方只传 DatabaseConnection

use std::collections::BTreeSet;

use chrono::Utc;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::http::extractors::CurrentUser;
use projecty_entity::operation_logs::{ActiveModel, Entity};
use projecty_entity::users;

use super::service::collect_uuids;

/// 审计日志差异字段 (各模块各不相同, 统一入口只收这些)
pub struct AuditLogParams {
    pub module: &'static str,
    pub action: String,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub target_type: String,
    pub target_id: Option<Uuid>,
    pub summary: String,
    pub diff: Option<serde_json::Value>,
    pub snapshot: Option<serde_json::Value>,
    pub output_snapshot: Option<serde_json::Value>,
    pub result: Option<&'static str>, // 默认 "success"; 只有 blocked 等特殊值才需要显式传
}

/// 在 diff 里快照这行涉及的人名，键是 UUID、值是写入那一刻的显示名。
///
/// 为什么放在写入侧：审计要能回答「当时这个人叫什么」。用户被硬删后 users 表查不到，
/// 读时再 enrich 也救不回来（2026-11-24 用户：右栏远端变更里人员显示成一串 hash）。
/// 成本是每条日志一次按主键的批量 IN 查询，不随 diff 里的引用数增长。
/// 老日志没有这个字段，读时按新口径显示「未知」，不做兼容回填。
async fn with_name_snapshot<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    diff: Option<Value>,
    actor: &CurrentUser,
) -> Result<Option<Value>, sea_orm::DbErr> {
    let Value::Object(mut obj) = diff.unwrap_or(Value::Null) else {
        // 非对象 diff 本来就不进 diff_display，别为了塞快照把它改坏。
        return Ok(None);
    };
    let mut ids: BTreeSet<Uuid> = BTreeSet::new();
    ids.insert(actor.user_id);
    for v in obj.values() {
        collect_uuids(v, &mut ids);
    }
    let mut names = Map::new();
    if !ids.is_empty() {
        for u in users::Entity::find()
            .filter(users::Column::Id.is_in(ids.into_iter().collect::<Vec<_>>()))
            .all(conn)
            .await?
        {
            let name = if u.display_name.is_empty() { u.account } else { u.display_name };
            names.insert(u.id.to_string(), Value::String(name));
        }
    }
    obj.insert("_names".to_owned(), Value::Object(names));
    Ok(Some(Value::Object(obj)))
}

/// 向 operation_logs 写入一条。
/// 返回新建记录的 id, 便于调用方关联。
pub async fn insert<C: ConnectionTrait + Send + Sync>(conn: &C, actor: &CurrentUser, p: AuditLogParams) -> Result<Uuid, sea_orm::DbErr> {
    let now = Utc::now();
    let id = Uuid::now_v7();
    let diff = with_name_snapshot(conn, p.diff, actor).await?;

    let am = ActiveModel {
        id: Set(id),
        actor_user_id: Set(actor.user_id),
        module: Set(p.module.to_owned()),
        action: Set(p.action),
        project_id: Set(p.project_id),
        task_id: Set(p.task_id),
        target_type: Set(p.target_type),
        target_id: Set(p.target_id),
        summary: Set(p.summary),
        diff: Set(diff),
        snapshot: Set(p.snapshot),
        request_source: Set(actor.request_source.as_str().to_owned()),
        api_key_id: Set(actor.api_key_id),
        input_snapshot: Set(actor.audit_ctx.as_ref().and_then(|c| c.input_snapshot.clone())),
        output_snapshot: Set(p.output_snapshot),
        agent_info: Set(actor.audit_ctx.as_ref().and_then(|c| c.agent_info.clone())),
        result: Set(p.result.unwrap_or("success").to_owned()),
        review_status: Set("none".to_owned()),
        review_note: Set(None),
        reviewed_by: Set(None),
        reviewed_at: Set(None),
        // 与访问日志 / 响应头同一个值：报障时给一个 id，就能把「这次请求写了什么」串起来。
        request_id: Set(crate::http::request_id::current()),
        commit_hash: Set(None),
        created_at: Set(now),
    };
    Entity::insert(am).exec(conn).await?;

    Ok(id)
}

/// 写入一条 agent 代码工作声明，带 `commit_hash` 作幂等键。
///
/// 与 [`insert`] 同构，唯一区别是多了 commit_hash 列。单独成函数是因为
/// `AuditLogParams` 有 40+ 处构造点，给它加字段会要求全部调用方同步修改；
/// 这个字段只有代码声明这一类日志用得上，不值得污染通用参数结构。
///
/// 幂等由 `idx_operation_logs_commit_hash`（部分唯一索引，仅非空）保证——
/// 重复 commit 的 INSERT 会因唯一键冲突返回 DbErr，调用方据此识别为「已记录」。
#[allow(dead_code)]
pub async fn insert_code_commit<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    p: AuditLogParams,
    commit_hash: &str,
) -> Result<Uuid, sea_orm::DbErr> {
    let now = Utc::now();
    let id = Uuid::now_v7();
    let diff = with_name_snapshot(conn, p.diff, actor).await?;
    let am = ActiveModel {
        id: Set(id),
        actor_user_id: Set(actor.user_id),
        module: Set(p.module.to_owned()),
        action: Set(p.action),
        project_id: Set(p.project_id),
        task_id: Set(p.task_id),
        target_type: Set(p.target_type),
        target_id: Set(p.target_id),
        summary: Set(p.summary),
        diff: Set(diff),
        snapshot: Set(p.snapshot),
        request_source: Set(actor.request_source.as_str().to_owned()),
        api_key_id: Set(actor.api_key_id),
        input_snapshot: Set(actor.audit_ctx.as_ref().and_then(|c| c.input_snapshot.clone())),
        output_snapshot: Set(p.output_snapshot),
        agent_info: Set(actor.audit_ctx.as_ref().and_then(|c| c.agent_info.clone())),
        result: Set(p.result.unwrap_or("success").to_owned()),
        review_status: Set("none".to_owned()),
        review_note: Set(None),
        reviewed_by: Set(None),
        reviewed_at: Set(None),
        request_id: Set(crate::http::request_id::current()),
        commit_hash: Set(Some(commit_hash.to_owned())),
        created_at: Set(now),
    };
    Entity::insert(am).exec(conn).await?;
    Ok(id)
}
