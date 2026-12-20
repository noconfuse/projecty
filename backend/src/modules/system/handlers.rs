//! 系统公开信息接口。

use axum::Json;

use crate::config::SERVER_VERSION;

/// GET /api/v1/version —— 公开只读。用户报障第一句就发这个。
pub async fn version() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "version": SERVER_VERSION,
        "service": "projecty-api",
    }))
}
