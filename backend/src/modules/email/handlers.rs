//! 邮件通知 HTTP handlers（docs/19 §8）：
//! /me/notification-settings —— 个人邮件偏好；/admin/smtp —— SMTP 配置。

use axum::{Json, extract::State};
use serde::Deserialize;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    modules::email::{
        self,
        service::{self, SmtpConfigInput},
    },
    state::AppState,
};

fn map_error(e: email::service::EmailError) -> AppError {
    match e {
        service::EmailError::Forbidden => AppError::access_denied("没有操作权限"),
        service::EmailError::InvalidInput(m) => AppError::bad_request(m),
        service::EmailError::Database(_) => AppError::internal("邮件服务暂时不可用"),
    }
}

// ---------- 个人邮件偏好 ----------

#[derive(Debug, Deserialize)]
pub struct UpdateNotificationSettingsRequest {
    pub email_notify_enabled: bool,
}

/// GET /me/notification-settings —— 读自己的邮件偏好。
pub async fn get_my_settings(State(s): State<AppState>, u: CurrentUser) -> Result<Json<ApiEnvelope<service::NotificationSettingsView>>, AppError> {
    Ok(success(service::get_my_settings(&s.db, &u).await.map_err(map_error)?))
}

/// PATCH /me/notification-settings —— 写自己的邮件偏好（范围与站内通知一致，单一开关）。
pub async fn update_my_settings(
    State(s): State<AppState>,
    u: CurrentUser,
    Json(req): Json<UpdateNotificationSettingsRequest>,
) -> Result<Json<ApiEnvelope<service::NotificationSettingsView>>, AppError> {
    Ok(success(service::update_my_settings(&s.db, &u, req.email_notify_enabled).await.map_err(map_error)?))
}

// ---------- SMTP 配置（超管） ----------

/// GET /admin/smtp —— 读 SMTP 配置（密码 masked）。
pub async fn get_smtp(State(s): State<AppState>, u: CurrentUser) -> Result<Json<ApiEnvelope<service::SmtpConfigView>>, AppError> {
    if !u.system_role.is_super_admin() {
        return Err(AppError::forbidden("仅超级管理员可查看 SMTP 配置"));
    }
    let cfg = service::read_smtp(&s.db).await.map_err(|e| AppError::internal(format!("读 SMTP 配置失败: {e:?}")))?;
    Ok(success(service::smtp_view(&cfg)))
}

/// PATCH /admin/smtp —— 写 SMTP 配置。
pub async fn update_smtp(State(s): State<AppState>, u: CurrentUser, Json(req): Json<SmtpConfigInput>) -> Result<Json<ApiEnvelope<service::SmtpConfigView>>, AppError> {
    Ok(success(service::update_smtp(&s.db, &u, req).await.map_err(map_error)?))
}

/// POST /admin/smtp/test —— 测试连接：给指定邮箱发一封 test.ping 邮件。
#[derive(Debug, Deserialize)]
pub struct SmtpTestRequest {
    pub to_email: String,
}

pub async fn test_smtp(State(s): State<AppState>, u: CurrentUser, Json(req): Json<SmtpTestRequest>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    if !u.system_role.is_super_admin() {
        return Err(AppError::forbidden("仅超级管理员可测试 SMTP"));
    }
    let to = req.to_email.trim();
    if to.is_empty() || !to.contains('@') {
        return Err(AppError::bad_request("收件邮箱格式无效"));
    }
    let cfg = service::read_smtp(&s.db).await.map_err(|e| AppError::internal(format!("读 SMTP 配置失败: {e:?}")))?;
    crate::modules::email::worker::send_test(to, &cfg.config).await.map_err(|m| AppError::bad_request(m))?;
    Ok(success(serde_json::json!({ "message": "测试邮件已发送" })))
}
