// 告警扫描 worker：里程碑到期通知（社区版保留）+ A/H 系列风险告警（企业版）
pub mod alert_scanner;
pub mod anomalies;
// A 系列（A1–A15）规则判定实现，位于公开仓之外的私有目录；社区版 detect 恒返回空。
#[cfg(feature = "enterprise")]
#[path = "../../../../../private-enterprise/backend/src/modules/audit/anomalies_rules.rs"]
pub mod anomalies_rules;
pub mod handlers;
pub mod risk;
pub mod routes;
pub mod rule_ignores;
pub mod service;
pub mod writer;
