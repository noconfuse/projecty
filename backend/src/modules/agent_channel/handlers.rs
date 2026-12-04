use axum::{
    Json,
    extract::{Query, State},
};

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    modules::agent_channel::service::{
        self, ActivityQuery, ActivityResponse, EventsQuery, EventsResponse, ReportCodeWorkRequest, ReportCodeWorkError,
    },
    state::AppState,
};

/// 本地运行器长轮询「该我处理的事件」。
///
/// 认证与其它接口完全一致（`X-API-Key` → `CurrentUser`）—— 所以**一把 Key 拉到的
/// 永远是它自己身份的事件**，运行器不需要、也没法指定「替谁拉」。
///
/// ⚠️ 这是**长轮询**：没有新事件时会把请求挂住（默认 25s，上限 55s）。
/// 部署时注意反向代理的读超时不能小于 `wait` 上限，否则连接会被中途掐断。
pub async fn events(State(state): State<AppState>, current_user: CurrentUser, Query(query): Query<EventsQuery>) -> Result<Json<ApiEnvelope<EventsResponse>>, AppError> {
    let response = service::fetch(&state.db, &current_user, &query).await.map_err(|error| {
        tracing::error!(?error, "agent channel fetch failed");
        AppError::internal("事件通道暂时不可用")
    })?;
    Ok(success(response))
}

/// 拉「这个连接干了什么」的增量流（agentd 的执行视图用）。
///
/// 与 `/agent/events` 的分工：
/// - `/agent/events` = **「该我动手了」的触发源**（长轮询、后端白名单过滤）。
/// - `/agent/activity` = **「我动了什么」的回执**（短请求、按游标增量）。
///
/// 两者用**同一把 Key** 认证，所以「哪把 Key 拉的」天然决定「拉谁的活动」——
/// 客户端不需要、也**没法**指定要看哪个连接的活动。
///
/// ⚠️ 这是**短请求**（不挂起），轮询间隔由客户端定；别指望它像 `/agent/events` 那样长挂。
pub async fn activity(State(state): State<AppState>, current_user: CurrentUser, Query(query): Query<ActivityQuery>) -> Result<Json<ApiEnvelope<ActivityResponse>>, AppError> {
    let response = service::fetch_activity(&state.db, &current_user, &query).await.map_err(|error| match error {
        // 用错身份 = 客户端的问题，明说。别混成 500 让人以为后端崩了。
        service::ActivityError::NotApiKey => AppError::forbidden(error.to_string()),
        service::ActivityError::Internal(_) => {
            tracing::error!(error = %error, "agent activity fetch failed");
            AppError::internal("活动流暂时不可用")
        }
    })?;
    Ok(success(response))
}

/// agent 完成一轮代码工作后声明归属（`POST /agent/code-work`）。
///
/// 认证与其它接口一致（`X-API-Key` → `CurrentUser`）——所以「哪把 Key 声明的」
/// 天然决定 actor，agent 不能替别人写。task_key 找不到 / 无权访问会明确报错，
/// 让 agent 知道声明没成功，不静默吞。
pub async fn report_code_work(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Json(req): Json<ReportCodeWorkRequest>,
) -> Result<Json<ApiEnvelope<service::ReportCodeWorkResponse>>, AppError> {
    let response = service::report_code_work(&state.db, &current_user, &req)
        .await
        .map_err(|error| match error {
            ReportCodeWorkError::ApiKeyRequired => AppError::forbidden(error.to_string()),
            ReportCodeWorkError::TaskNotFound => AppError::not_found(error.to_string()),
            ReportCodeWorkError::Forbidden => AppError::forbidden(error.to_string()),
            ReportCodeWorkError::InvalidInput(_) => AppError::bad_request(error.to_string()),
            ReportCodeWorkError::Internal(_) => {
                tracing::error!(?error, "agent report_code_work failed");
                AppError::internal("代码工作声明失败")
            }
        })?;
    Ok(success(response))
}
