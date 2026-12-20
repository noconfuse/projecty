//! Kill Switch Admin API — 仅超级管理员可操作。
//!
//! POST /api/v1/admin/kill-switch — 开启或关闭紧急切断
//! GET  /api/v1/admin/kill-switch —  查询当前状态

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};

use crate::{
    application::authz,
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    state::AppState,
};
use projecty_entity::system_settings;
use sea_orm::{ActiveModelTrait, EntityTrait, Set};

#[derive(Debug, Deserialize)]
pub struct ToggleRequest {
    pub active: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct KillSwitchStatus {
    pub active: bool,
    pub reason: Option<String>,
    pub by: Option<uuid::Uuid>,
    pub at: Option<chrono::DateTime<chrono::Utc>>,
}

/// GET /api/v1/admin/kill-switch — 查询当前状态。仅超管。
pub async fn get_kill_switch(State(state): State<AppState>, user: CurrentUser) -> Result<Json<ApiEnvelope<KillSwitchStatus>>, AppError> {
    authz::require_super_admin(user.system_role).map_err(|_| AppError::forbidden("只有超级管理员可以查看 Kill Switch 状态"))?;

    let active = *state.kill_switch.read().await;

    // 从 DB 读一下详情 (reason / by / at)
    let status = system_settings::Entity::find_by_id("singleton")
        .one(&state.db)
        .await
        .ok()
        .flatten()
        .map(|s| KillSwitchStatus {
            active: s.kill_switch_active,
            reason: s.kill_switch_reason,
            by: s.kill_switch_by,
            at: s.kill_switch_at,
        })
        .unwrap_or_else(|| KillSwitchStatus {
            active,
            reason: None,
            by: None,
            at: None,
        });

    Ok(success(status))
}

/// POST /api/v1/admin/kill-switch — 开启或关闭紧急切断。仅超管。
///
/// 开启时必须传 reason (为什么要开)。关闭时 reason 可选。
pub async fn toggle_kill_switch(State(state): State<AppState>, user: CurrentUser, Json(payload): Json<ToggleRequest>) -> Result<Json<ApiEnvelope<KillSwitchStatus>>, AppError> {
    authz::require_super_admin(user.system_role).map_err(|_| AppError::forbidden("只有超级管理员可以操作 Kill Switch"))?;

    if payload.active && payload.reason.as_deref().map_or(true, |r| r.trim().is_empty()) {
        return Err(AppError::bad_request("开启 Kill Switch 必须填写原因"));
    }

    // 1. 更新内存缓存
    {
        let mut guard = state.kill_switch.write().await;
        *guard = payload.active;
    }

    // 关闭时状态归零 (reason/by/at 清空); 开启时记录操作者与时间
    let now = chrono::Utc::now();
    let new_reason = if payload.active { payload.reason.clone() } else { None };
    let new_by = if payload.active { Some(user.user_id) } else { None };
    let new_at = if payload.active { Some(now) } else { None };

    // 2. 持久化到 DB (singleton 行 migration 已预插, 直接 update)
    match system_settings::Entity::find_by_id("singleton").one(&state.db).await.ok().flatten() {
        Some(m) => {
            let mut am: system_settings::ActiveModel = m.into();
            am.kill_switch_active = Set(payload.active);
            am.kill_switch_reason = Set(new_reason.clone());
            am.kill_switch_by = Set(new_by);
            am.kill_switch_at = Set(new_at);
            am.updated_at = Set(now);
            let _ = am.update(&state.db).await;
        }
        None => {
            // 极端情况: migration 跑了但 singleton 行丢了, 插一条
            let new_am = system_settings::ActiveModel {
                id: Set("singleton".to_owned()),
                kill_switch_active: Set(payload.active),
                kill_switch_reason: Set(new_reason.clone()),
                kill_switch_by: Set(new_by),
                kill_switch_at: Set(new_at),
                updated_at: Set(now),
                ..Default::default()
            };
            let _ = system_settings::Entity::insert(new_am).exec(&state.db).await;
        }
    }

    let status = KillSwitchStatus {
        active: payload.active,
        reason: new_reason,
        by: new_by,
        at: new_at,
    };

    tracing::warn!(
        operator = %user.user_id,
        active = payload.active,
        reason = ?payload.reason,
        "kill switch toggled"
    );

    Ok(success(status))
}
