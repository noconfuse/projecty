//! A 系列异常事件：API 契约类型 + detect 分派。
//!
//! 规则判定实现（A1–A15）仅在企业版编译（anomalies_rules.rs）；
//! 社区版 detect 恒返回空列表，二进制里不含任何异常规则文案与阈值。

use chrono::{DateTime, Duration, Utc};
use sea_orm::{DatabaseConnection, DbErr};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::risk::RiskLevel;

#[derive(Debug, Deserialize)]
pub struct AnomalyQuery {
    pub project_id: Option<Uuid>,
    /// 回看窗口：`30m` / `24h`（默认） / `7d`，钳制在 [15min, 7d]
    pub window: Option<String>,
}

impl AnomalyQuery {
    pub fn parsed_window(&self) -> Duration {
        let raw = self.window.as_deref().unwrap_or("24h");
        let (num, unit) = raw.split_at(raw.len().saturating_sub(1));
        let n: i64 = num.parse().unwrap_or(24);
        let d = match unit {
            "m" => Duration::minutes(n),
            "h" => Duration::hours(n),
            "d" => Duration::days(n),
            _ => Duration::hours(24),
        };
        d.clamp(Duration::minutes(15), Duration::days(7))
    }
}

/// 聚合后的异常事件（不是逐条日志，见 docs/14 §5.3）。
#[derive(Debug, Serialize)]
pub struct AnomalyEvent {
    /// 规则编号：A1/A2/A3/A4/A5/A7/A8/A9/A11/A12/A13/A14/A15
    pub rule: &'static str,
    pub level: RiskLevel,
    pub summary: String,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub task_key: Option<String>,
    pub api_key_id: Option<Uuid>,
    pub key_prefix: Option<String>,
    /// wiki 类事件（A11/A12）的文档 id；task 类事件为 None
    pub target_id: Option<Uuid>,
    /// wiki 类事件的文档标题（enrich 阶段补）
    pub wiki_title: Option<String>,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    pub event_count: i64,
    /// 命中的日志 id 样本（最多 20 条，前端可跳转日志集合）
    pub sample_log_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct AnomalyListResponse {
    pub items: Vec<AnomalyEvent>,
    pub since: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

/// 权限范围（与 admin_logs 一致）：None = super_admin 全量；
/// Some(ids) = 自己的操作 OR 自己管理的项目内操作。
pub struct AnomalyScope {
    pub actor_user_id: Uuid,
    pub managed_project_ids: Option<Vec<Uuid>>,
    pub project_id: Option<Uuid>,
}

/// 检测入口：企业版跑 A1–A15 规则判定；社区版恒返回空（API 契约不变）。
pub async fn detect(db: &DatabaseConnection, scope: &AnomalyScope, since: DateTime<Utc>) -> Result<Vec<AnomalyEvent>, DbErr> {
    #[cfg(feature = "enterprise")]
    { super::anomalies_rules::detect(db, scope, since).await }
    #[cfg(not(feature = "enterprise"))]
    {
        let _ = (db, scope, since);
        Ok(Vec::new())
    }
}
