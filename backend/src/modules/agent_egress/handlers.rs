// SPDX-License-Identifier: LicenseRef-Projecty-Enterprise
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    state::AppState,
};

use super::service::{self, EgressEventInput, ListFilter};

/// 查询范围（docs/07 权限分层）：本机行为审计只有超管能跨员工看。
///
/// - 超管：`requested` 原样透传，`None` = 全站；
/// - 非超管（含项目负责人 / 普通成员）：**强制锁定到自己**，
///   URL 里传别人的 `user_id` 一律忽略 —— 不能靠改 query 看到别人的命令原文。
fn scope_user_id(requested: Option<Uuid>, current_user: &CurrentUser) -> Option<Uuid> {
    if current_user.system_role.is_super_admin() {
        requested
    } else {
        Some(current_user.user_id)
    }
}

/// 批量上报。X-API-Key 鉴权，**事件体里的 actor 只当展示名**，
/// 真实身份取凭证属主 —— 防止员工伪造别人。
pub async fn ingest(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Json(body): Json<IngestRequest>,
) -> Result<Json<ApiEnvelope<IngestResponse>>, Response> {
    if body.events.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "events 不能为空").into_response());
    }
    if body.events.len() > 500 {
        return Err((StatusCode::BAD_REQUEST, "单批最多 500 条").into_response());
    }
    match service::ingest(&state.db, current_user.user_id, current_user.api_key_id, body.events).await {
        Ok(inserted) => Ok(success(IngestResponse { accepted: inserted })),
        Err(e) => {
            tracing::error!(error = %format!("{e:?}"), "agent egress 事件落库失败");
            Err(AppError::internal("上报失败，请稍后重试").into_response())
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct IngestRequest {
    pub events: Vec<EgressEventInput>,
}

#[derive(Debug, serde::Serialize)]
pub struct IngestResponse {
    /// 受理条数（通过校验交给 DB 的条数；重复上报由唯一索引静默跳过）。
    pub accepted: usize,
}

/// 管理查询：仅超管。普通用户不能看别人的审计事件。
#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub user_id: Option<Uuid>,
    pub risk: Option<String>,
    pub run_id: Option<String>,
    pub limit: Option<u64>,
}

pub async fn list(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<ApiEnvelope<Vec<projecty_entity::agent_egress_events::Model>>>, Response> {
    let f = ListFilter {
        user_id: scope_user_id(q.user_id, &current_user),
        risk: q.risk,
        run_id: q.run_id,
        limit: q.limit.unwrap_or(100),
    };
    match service::list(&state.db, f).await {
        Ok(rows) => Ok(success(rows)),
        Err(e) => {
            tracing::error!(error = %format!("{e:?}"), "agent egress 审计查询失败");
            Err(AppError::internal("查询失败").into_response())
        }
    }
}

/// 批量上报执行链路。X-API-Key 鉴权，属主取凭证，不信事件体里的 actor。
pub async fn ingest_traces(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Json(body): Json<IngestTracesRequest>,
) -> Result<Json<ApiEnvelope<IngestResponse>>, Response> {
    if body.traces.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "traces 不能为空").into_response());
    }
    if body.traces.len() > 100 {
        return Err((StatusCode::BAD_REQUEST, "单批最多 100 条链路").into_response());
    }
    let mut accepted = 0usize;
    for t in body.traces {
        match service::ingest_trace(&state.db, current_user.user_id, current_user.api_key_id, t).await {
            Ok(inserted) => if inserted { accepted += 1 },
            Err(e) => {
                tracing::error!(error = %format!("{e:?}"), "agent 链路落库失败");
                return Err(AppError::internal("链路上报失败").into_response());
            }
        }
    }
    Ok(success(IngestResponse { accepted }))
}

#[derive(Debug, Deserialize)]
pub struct IngestTracesRequest {
    pub traces: Vec<service::TraceInput>,
}

#[derive(Debug, Deserialize)]
pub struct TraceListQuery {
    pub user_id: Option<Uuid>,
    pub risk: Option<String>,
    pub limit: Option<u64>,
}

/// 链路列表：超管可跨员工筛；其他人只看自己的链路。
pub async fn list_traces(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Query(q): Query<TraceListQuery>,
) -> Result<Json<ApiEnvelope<Vec<projecty_entity::agent_run_traces::Model>>>, Response> {
    let f = service::TraceFilter {
        user_id: scope_user_id(q.user_id, &current_user),
        risk: q.risk,
        limit: q.limit.unwrap_or(100),
    };
    match service::list_traces(&state.db, f).await {
        Ok(mut rows) => {
            // 被忽略的 E 规则不再计入 flags / risk（与 H 系列读时过滤同口径）。
            if let Ok(ignores) = crate::modules::audit::rule_ignores::load_ignores(&state.db).await {
                for row in &mut rows {
                    service::apply_ignores(row, &ignores);
                }
            }
            Ok(success(rows))
        }
        Err(e) => {
            tracing::error!(error = %format!("{e:?}"), "agent 链路查询失败");
            Err(AppError::internal("查询失败").into_response())
        }
    }
}

/// 单条链路详情（含 steps 命令原文）：超管可看任意 run；其他人只能看自己的 run。
/// 越权时返回 `None`（假装不存在），不回 403 —— 避免泄露"这个 run_id 存在"这件事本身。
pub async fn get_trace(
    State(state): State<AppState>,
    current_user: CurrentUser,
    axum::extract::Path(run_id): axum::extract::Path<String>,
) -> Result<Json<ApiEnvelope<Option<projecty_entity::agent_run_traces::Model>>>, Response> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let mut q = projecty_entity::agent_run_traces::Entity::find()
        .filter(projecty_entity::agent_run_traces::Column::RunId.eq(&run_id));
    // 非超管：叠加 user_id 约束，猜到别人的 run_id 也查不出来。
    if !current_user.system_role.is_super_admin() {
        q = q.filter(projecty_entity::agent_run_traces::Column::UserId.eq(current_user.user_id));
    }
    let mut row = q
        .one(&state.db)
        .await
        .map_err(|e| {
            tracing::error!(error = %format!("{e:?}"), "agent 链路详情查询失败");
            AppError::internal("查询失败").into_response()
        })?;
    // 读取时也打码一道：修复前落库的明文历史数据不会在页面上漏出来。
    if let Some(t) = row.as_mut() {
        if let Some(serde_json::Value::Object(map)) = t.trace.as_mut() {
            if let Some(serde_json::Value::Array(steps)) = map.get_mut("steps") {
                for s in steps {
                    if let Some(obj) = s.as_object_mut() {
                        if let Some(serde_json::Value::String(target)) = obj.get_mut("target") {
                            *target = super::redact::redact(target);
                        }
                    }
                }
            }
        }
        if let Ok(ignores) = crate::modules::audit::rule_ignores::load_ignores(&state.db).await {
            service::apply_ignores(t, &ignores);
        }
    }
    Ok(success(row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::permissions::SystemRole;

    #[test]
    fn non_admin_cannot_scope_to_another_user() {
        let mut u = CurrentUser::dev_user();
        u.system_role = SystemRole::User;
        let other = Uuid::now_v7();
        // 普通成员即使传了别人的 user_id，也被强制拉回自己。
        assert_eq!(scope_user_id(Some(other), &u), Some(u.user_id));
        // 不传也是自己，不是"全站"。
        assert_eq!(scope_user_id(None, &u), Some(u.user_id));
    }

    #[test]
    fn admin_scope_is_honored() {
        let u = CurrentUser::dev_user(); // super_admin
        let other = Uuid::now_v7();
        assert_eq!(scope_user_id(Some(other), &u), Some(other));
        // 超管不传 = 全站（None）。
        assert_eq!(scope_user_id(None, &u), None);
    }
}

/// Agent 级风险汇总：超管看全部；其他人只看自己（按凭证属主聚合）。
#[derive(Debug, Deserialize)]
pub struct AgentRiskQuery {
    pub days: Option<i64>,
}

pub async fn agent_risk(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Query(q): Query<AgentRiskQuery>,
) -> Result<Json<ApiEnvelope<Vec<service::AgentRiskRow>>>, Response> {
    let only_user = scope_user_id(None, &current_user);
    let days = q.days.unwrap_or(7).clamp(1, 90);
    match service::agent_risk_summary(&state.db, days, only_user).await {
        Ok(rows) => Ok(success(rows)),
        Err(e) => {
            tracing::error!(error = %format!("{e:?}"), "agent 风险汇总失败");
            Err(AppError::internal("查询失败").into_response())
        }
    }
}

/// 处置台：按 (Key, Agent 类型) 聚合风险。超管看全部，其他人只看自己。
#[derive(Debug, Deserialize)]
pub struct KeyRiskQuery {
    pub days: Option<i64>,
}

pub async fn key_risks(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Query(q): Query<KeyRiskQuery>,
) -> Result<Json<ApiEnvelope<Vec<service::KeyRiskRow>>>, Response> {
    let only_user = scope_user_id(None, &current_user);
    let days = q.days.unwrap_or(7).clamp(1, 90);
    match service::key_risk_summary(&state.db, days, only_user).await {
        Ok(rows) => Ok(success(rows)),
        Err(e) => {
            tracing::error!(error = %format!("{e:?}"), "Key 风险处置台聚合失败");
            Err(AppError::internal("查询失败").into_response())
        }
    }
}
