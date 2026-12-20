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

/// GET /api/v1/capabilities —— 公开只读。前端据此决定企业功能显示真实数据还是购买门。
///
/// 与后端路由注册严格同源：`enterprise = true` 当且仅当 `agent_egress` 模块被编进二进制
/// （见 `http/routes.rs::enterprise_routes`）。社区版这里恒 false——不是运行时开关，
/// 是构建时就没编进来，前端无法靠改一个布尔值把判定逻辑变出来。
pub async fn capabilities() -> Json<serde_json::Value> {
    let enterprise = {
        #[cfg(feature = "enterprise")]
        {
            projecty_enterprise::enterprise_available()
        }
        #[cfg(not(feature = "enterprise"))]
        {
            false
        }
    };
    Json(serde_json::json!({
        "enterprise": enterprise,
        "features": {
            "agent_egress": enterprise,
            "key_risk_desk": enterprise,
            "run_trace": enterprise,
            // 审计风险规则（H1–H25 静态定级 + A1–A15 时序异常）判定实现仅企业版编译。
            "audit_risk": enterprise,
        }
    }))
}
