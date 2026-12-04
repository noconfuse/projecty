//! Agent 角色技能包帮助页 (docs/17 §3.1 修订版)。
//!
//! skill 文件 (mcp-adapter/skills/) 是唯一事实源, 后端构建期 include_str! 嵌入,
//! 通过只读接口下发给前端"Agent 接入指南", 与 mcp-adapter prompts 下发共用同一批文件。

pub mod handlers;
pub mod routes;
