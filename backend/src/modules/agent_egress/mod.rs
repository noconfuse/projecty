// SPDX-License-Identifier: LicenseRef-Projecty-Enterprise
//! Agent 出站审计事件上报与查询（docs/07 P2）。
//!
//! 员工机器上的朴捷助手把本机 `~/.projecty/projecty/egress/*.jsonl` 批量上报到
//! **客户内网**的朴捷网站端，管理员在此审查 / 风险评估。
//!
//! 身份口径：上报接口用 `X-API-Key`（走 `CurrentUser` extractor），`user_id` 取凭证属主，
//! **不信事件体里的 actor 字符串**（那是人话连接名，可改，不作身份）。
//! 查询接口限超管 —— 审计数据能看出员工行为，不该普通用户互相看。

pub mod handlers;
/// 命令原文脱敏（docs/07 P2）：审计不能成为第二个泄露源。
pub mod redact;
/// E 系列执行链风险规则（docs/07 P2）。
pub mod rules;
pub mod routes;
pub mod service;
