pub mod admin;
/// 企业版专属：Agent 出站审计 / E 系列风险判定 / Key 处置台。
/// 社区版构建（无 `enterprise` feature）根本不编译这套代码——
/// 不是靠运行时开关藏起来，是判定逻辑压根不在二进制里。
#[cfg(feature = "enterprise")]
pub mod agent_egress;
pub mod agent_channel;
pub mod agent_skills;
pub mod attachments;
pub mod audit;
pub mod auth;
pub mod comments;
pub mod custom_fields;
pub mod departments;
pub mod doc_templates;
pub mod email;
pub mod handovers;
pub mod invites;
pub mod milestones;
pub mod notifications;
pub mod periods;
pub mod project_templates;
pub mod projects;
pub mod search;
pub mod stats;
pub mod storage;
pub mod system;
pub mod tasks;
pub mod transition_rules;
pub mod users;
pub mod webhooks;
pub mod wiki;
pub mod wiki_links;
pub mod work_logs;
