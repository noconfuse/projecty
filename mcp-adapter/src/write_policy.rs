//! 云端写工具判定表 —— 前置策略钩子用它决定「哪些调用要先问过本地审批服务」。
//!
//! ⚠️ 这份表必须与 `projecty-agent/agentd/src/assistant/cloud_access.rs::classify_tool`
//!    **语义一致**：内置助手在那边拦写操作，外部客户端在本模块这边拦。
//!    两边都是「读工具放行、写工具拦下、高风险永不允许会话豁免」。
//!
//! 权威定义在 agent 仓（那里还有实体/动作细分用于门阀卡标题）；本表只保留钩子需要的
//! 两件事：是不是写工具、是不是高风险。新增 MCP 工具时两边都要同步 —— 本文件末尾的
//! 穷尽性测试保证 website 侧不漏，agent 侧的 `every_mcp_tool_is_classified_or_whitelisted_as_read`
//! 保证那一侧不漏。
//!
//! 注意：`propose_decomposition` 只产出计划、不落库，属于读工具；真正的落库发生在人
//! 确认之后由前端发起，那一步走 `create_task` 等工具，自然会被拦。

const WRITE_TOOLS: &[&str] = &[
    // 任务
    "create_task",
    "create_subtask",
    "create_task_chain",
    "delete_task",
    "update_task",
    "transition_task",
    "set_task_custom_fields",
    "comment_task",
    "upload_task_attachment",
    "report_code_work",
    "set_work_log",
    // 任务依赖
    "add_task_dependency",
    "remove_task_dependency",
    // 项目
    "create_project",
    "create_project_from_template",
    "update_project",
    "reorder_statuses",
    // 状态列
    "create_status",
    "update_status",
    "delete_status",
    // 项目成员
    "add_project_member",
    "create_invite_link",
    "revoke_invite_link",
    // 里程碑
    "create_milestone",
    "update_milestone",
    // 迭代周期
    "create_period",
    "start_period",
    "defer_period_tasks",
    "close_period",
    // 流转规则
    "create_transition_rule",
    "update_transition_rule",
    "delete_transition_rule",
    // 自定义字段
    "create_custom_field",
    // 部门
    "create_department",
    "update_department",
    "delete_department",
    // Wiki
    "wiki_create",
    "wiki_create_bookmark",
    "wiki_write_content",
    "wiki_edit_content",
    "wiki_update_title",
    "wiki_resolve_annotation",
    "wiki_restore_version",
    "link_task_wiki",
    "unlink_task_wiki",
    // 交接单
    "create_handover",
    "delete_handover",
    // 变更审批单
    "approve_pending_change",
    "reject_pending_change",
    // 通知
    "mark_notification_read",
    "mark_all_notifications_read",
    "update_my_notification_settings",
];

/// 高风险写：删除动作（含 revoke / close / unlink）+ 审批决定 + 版本回滚。
/// 与 agent 仓 `is_high_risk_tool` 同一口径：不进「本次会话始终允许」例外。
const HIGH_RISK_TOOLS: &[&str] = &[
    "delete_task",
    "remove_task_dependency",
    "delete_status",
    "revoke_invite_link",
    "close_period",
    "delete_transition_rule",
    "delete_department",
    "unlink_task_wiki",
    "delete_handover",
    "approve_pending_change",
    "reject_pending_change",
    "wiki_restore_version",
];

/// 是不是需要前置审批的云端写工具。读工具返回 false，直接放行。
pub fn is_write_tool(name: &str) -> bool {
    WRITE_TOOLS.contains(&name)
}

/// 是不是高风险写（永不允许会话豁免）。
pub fn is_high_risk(name: &str) -> bool {
    HIGH_RISK_TOOLS.contains(&name)
}

/// 门阀卡上的标题：给审批服务展示用，说人话不说工具名。
/// 实体/动作的细分以 agent 仓 `cloud_access.rs` 为准，这里给一份并列对照；
/// 未列出的写工具统一叫「云端写操作」，不影响判定。
pub fn title(name: &str) -> &'static str {
    match name {
        "create_task" | "create_subtask" | "create_task_chain" => "任务 · 新增",
        "delete_task" => "任务 · 删除",
        "update_task"
        | "transition_task"
        | "set_task_custom_fields"
        | "comment_task"
        | "upload_task_attachment"
        | "report_code_work"
        | "set_work_log" => "任务 · 修改",
        "add_task_dependency" => "任务依赖 · 新增",
        "remove_task_dependency" => "任务依赖 · 删除",
        "create_project" | "create_project_from_template" => "项目 · 新增",
        "update_project" | "reorder_statuses" => "项目 · 修改",
        "create_status" => "状态列 · 新增",
        "update_status" => "状态列 · 修改",
        "delete_status" => "状态列 · 删除",
        "add_project_member" | "create_invite_link" => "项目成员 · 新增",
        "revoke_invite_link" => "项目成员 · 删除",
        "create_milestone" => "里程碑 · 新增",
        "update_milestone" => "里程碑 · 修改",
        "create_period" | "start_period" => "迭代周期 · 新增",
        "defer_period_tasks" => "迭代周期 · 修改",
        "close_period" => "迭代周期 · 删除",
        "create_transition_rule" => "流转规则 · 新增",
        "update_transition_rule" => "流转规则 · 修改",
        "delete_transition_rule" => "流转规则 · 删除",
        "create_custom_field" => "自定义字段 · 新增",
        "create_department" => "部门 · 新增",
        "update_department" => "部门 · 修改",
        "delete_department" => "部门 · 删除",
        "wiki_create" | "wiki_create_bookmark" | "wiki_write_content" => "Wiki 文档 · 新增",
        "wiki_edit_content"
        | "wiki_update_title"
        | "wiki_resolve_annotation"
        | "link_task_wiki" => "Wiki 文档 · 修改",
        "wiki_restore_version" => "Wiki 文档 · 回滚",
        "unlink_task_wiki" => "Wiki 文档 · 删除",
        "create_handover" => "交接单 · 新增",
        "delete_handover" => "交接单 · 删除",
        "approve_pending_change" | "reject_pending_change" => "变更审批单 · 决定",
        "mark_notification_read"
        | "mark_all_notifications_read"
        | "update_my_notification_settings" => "通知 · 修改",
        _ => "云端写操作",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 穷尽性护栏：tools.rs 里 `td(...)` 声明的每个工具，要么进写表，要么显式列进读白名单。
    /// 新增工具忘了判定 ⇒ 红（漏判 = 绕过前置门阀，等于没做）。
    #[test]
    fn every_tool_is_classified() {
        let src = include_str!("./tools.rs");
        let mut names: Vec<String> = Vec::new();
        let mut i = 0;
        while let Some(pos) = src[i..].find("td(") {
            let start = i + pos + 3;
            let rest = src[start..].trim_start();
            if let Some(q) = rest.strip_prefix('"')
                && let Some(end) = q.find('"')
            {
                names.push(q[..end].to_owned());
            }
            i = start;
        }
        names.sort();
        names.dedup();
        assert!(
            names.len() >= 80,
            "工具名提取异常，只拿到 {} 个",
            names.len()
        );

        let unclassified: Vec<&String> = names
            .iter()
            .filter(|n| !is_write_tool(n) && !is_read_tool(n))
            .collect();
        assert!(
            unclassified.is_empty(),
            "这些工具没判定读写（漏了 = 绕过门阀）：{unclassified:?}"
        );
    }

    /// 读工具白名单。与 agent 仓 `cloud_access.rs` 的 `is_read_tool` 同一份。
    fn is_read_tool(name: &str) -> bool {
        const READ: &[&str] = &[
            "list_projects",
            "get_project",
            "list_task_chain_templates",
            "propose_decomposition",
            "get_task",
            "get_pending_change",
            "list_handovers",
            "list_task_attachments",
            "download_task_attachment",
            "search_tasks",
            "list_comments",
            "list_task_dependencies",
            "list_notifications",
            "get_project_summary",
            "get_project_efficiency",
            "list_work_logs",
            "list_project_templates",
            "list_custom_fields",
            "list_transition_rules",
            "export_tasks",
            "search_people",
            "list_users",
            "me",
            "list_my_notification_settings",
            "list_departments",
            "list_invite_links",
            "wiki_list",
            "wiki_get",
            "list_doc_templates",
            "wiki_read_content",
            "wiki_list_annotations",
            "wiki_search",
            "wiki_list_versions",
            "wiki_get_version",
            "list_milestones",
            "list_periods",
            "list_task_wiki_links",
            "search_all",
        ];
        READ.contains(&name)
    }

    #[test]
    fn high_risk_is_always_write() {
        for name in HIGH_RISK_TOOLS {
            assert!(is_write_tool(name), "高风险工具 {name} 没进写表");
        }
    }
}
