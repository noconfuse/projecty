//! 邮件 subject / body 生成（docs/19 §7）。
//! body 为 HTML 模板，纯函数无副作用，便于单测。

use super::service::{
    KIND_ASSIGNED, KIND_CHANGE_APPROVAL_REQUESTED, KIND_CHANGE_APPROVED, KIND_CHANGE_REJECTED, KIND_COMMENTED, KIND_CREATED, KIND_DEFERRED, KIND_DELETED, KIND_DOC_ANNOTATED, KIND_DOC_CHANGED,
    KIND_DOC_MENTIONED, KIND_MENTIONED, KIND_MILESTONE_DUE, KIND_MILESTONE_REACHED, KIND_PARENT_READY, KIND_PERIOD_CLOSE_SUGGESTED, KIND_PERIOD_CLOSED, KIND_PERIOD_STARTED, KIND_PROJECT_ADDED,
    KIND_REBLOCKED, KIND_RESTORED, KIND_REVIEW_REQUESTED, KIND_RISK_ALERT, KIND_STATUS_CHANGED, KIND_UNBLOCKED, KIND_UPDATED,
};

/// 截断到 n 个字符（按 char 数，避免撑破列宽 / 邮件标题）。
fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// 事件类型 → 邮件标题（中文）。
fn title_of(kind: &str, task_key: Option<&str>, summary: &str) -> String {
    let task = task_key.unwrap_or("任务");
    match kind {
        KIND_CREATED => format!("[朴捷] 任务 {task} 已创建"),
        KIND_ASSIGNED => format!("[朴捷] 任务 {task} 已指派给你"),
        KIND_REVIEW_REQUESTED => format!("[朴捷] 任务 {task} 待你评审"),
        KIND_COMMENTED => format!("[朴捷] 任务 {task} 有新评论"),
        KIND_STATUS_CHANGED => format!("[朴捷] 任务 {task} 状态变更"),
        KIND_MENTIONED => format!("[朴捷] 任务 {task} 提到了你"),
        KIND_DELETED => format!("[朴捷] 任务 {task} 已删除"),
        KIND_RESTORED => format!("[朴捷] 任务 {task} 已恢复"),
        // 前置清完、可以开工：收件人是**被阻塞任务的负责人**，正是该动手的人。
        KIND_UNBLOCKED => format!("[朴捷] 任务 {task} 可以开工了"),
        // 前置回退（可以开工的反向）：收件人是**被阻塞任务的负责人**，其产出依据可能变化。
        KIND_REBLOCKED => format!("[朴捷] 任务 {task} 的前置已回退"),
        // 子任务全部完成：收件人是**主任务负责人**，该去填交接单、推进评审了。
        KIND_PARENT_READY => format!("[朴捷] 任务 {task} 的子任务已全部完成，可以推进评审"),
        KIND_UPDATED => format!("[朴捷] 任务 {task} 有更新"),
        KIND_DEFERRED => format!("[朴捷] 任务 {task} 已顺延"),
        // L2 高危变更审批：summary 已含中文明细，直接吃 summary（与下方无 task_key 组同理，
        // 但这组**有** task_key，单独给标题更醒目）。
        KIND_CHANGE_APPROVAL_REQUESTED => format!("[朴捷] 任务 {task} 有高危变更待你审批"),
        KIND_CHANGE_APPROVED => format!("[朴捷] 任务 {task} 的高危变更已批准生效"),
        KIND_CHANGE_REJECTED => format!("[朴捷] 任务 {task} 的高危变更被拒绝"),
        KIND_RISK_ALERT => format!("[朴捷] 风险告警：{}", truncate(summary, 30)),
        // ⚠️ 以下都**没有 task_key**（`task` 会退化成字面量「任务」）⇒ 直接吃 summary，
        //    它已经是「张三 开启了周期《2026 Q4》…」「文档提到了你」这种完整句。
        //    漏加分支会落到最下面的通用兜底（`[朴捷] 通知：…` 且被截到 30 字）。
        KIND_DOC_CHANGED
        | KIND_DOC_MENTIONED
        | KIND_DOC_ANNOTATED
        | KIND_PERIOD_STARTED
        | KIND_PERIOD_CLOSED
        | KIND_PERIOD_CLOSE_SUGGESTED
        | KIND_MILESTONE_REACHED
        | KIND_MILESTONE_DUE
        | KIND_PROJECT_ADDED => {
            format!("[朴捷] {}", truncate(summary, 60))
        }
        _ => format!("[朴捷] 通知：{}", truncate(summary, 30)),
    }
}

/// 生成邮件主题（入队时快照）。长度限制 200，防超长 summary 撑破列宽。
pub fn subject_of(kind: &str, task_key: Option<&str>, summary: &str) -> String {
    let mut s = title_of(kind, task_key, summary);
    if s.chars().count() > 200 {
        s = s.chars().take(200).collect::<String>();
    }
    s
}

/// HTML body：事件标题 + 摘要 + 项目/任务 + 时间，任务关联时附链接。
/// `base_url` 为空则不给链接（自托管部署未配置时）。
/// `doc_id` 为**文档变更通知**专用（docs/15 §7）：有值时链接指向文档页而非任务页。
pub fn body_of(kind: &str, project_key: Option<&str>, task_key: Option<&str>, doc_id: Option<uuid::Uuid>, summary: &str, created_at: &chrono::DateTime<chrono::Utc>, base_url: Option<&str>) -> String {
    let title = title_of(kind, task_key, summary);
    let link_html = match (base_url, task_key, doc_id) {
        (Some(base), Some(tk), _) => format!(
            r#"<p style="margin:16px 0 0"><a href="{}/tasks/{}" style="color:#1f6feb;text-decoration:none">打开任务 {}</a></p>"#,
            base.trim_end_matches('/'),
            tk,
            tk
        ),
        (Some(base), None, Some(wid)) => format!(
            r#"<p style="margin:16px 0 0"><a href="{}/wiki/{}" style="color:#1f6feb;text-decoration:none">打开文档</a></p>"#,
            base.trim_end_matches('/'),
            wid
        ),
        // 无任务、无文档，但有项目（周期 / 里程碑 / 风险告警 / 被加入项目）⇒ 指向项目页，
        // 否则这类邮件会一个可点的链接都没有。
        (Some(base), None, None) => match project_key {
            Some(pk) => format!(
                r#"<p style="margin:16px 0 0"><a href="{}/projects/{}" style="color:#1f6feb;text-decoration:none">打开项目</a></p>"#,
                base.trim_end_matches('/'),
                pk
            ),
            None => String::new(),
        },
        _ => String::new(),
    };
    let project = project_key.map(|s| format!("项目 <code>{}</code>", html_escape(s))).unwrap_or_default();
    let time = created_at.format("%Y-%m-%d %H:%M").to_string();
    format!(
        r#"<div style="font-family:-apple-system,Segoe UI,Roboto,Helvetica,Arial,sans-serif;max-width:600px;margin:0 auto;padding:24px;color:#1f2328;line-height:1.6">
  <h2 style="margin:0 0 8px;font-size:18px">{title}</h2>
  <p style="margin:0;color:#57606a;font-size:13px">{project}</p>
  <p style="margin:12px 0 0;white-space:pre-wrap;color:#1f2328">{summary}</p>
  <p style="margin:6px 0 0;color:#57606a;font-size:12px">时间：{time}</p>
  {link_html}
</div>"#,
        title = html_escape(&title),
        project = project,
        summary = html_escape(summary),
        time = time,
        link_html = link_html,
    )
}

/// 转义 HTML 特殊字符（summary 可能来自用户输入/日志）。
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn subject_contains_task_key_and_chinese_title() {
        let s = subject_of(KIND_ASSIGNED, Some("PROJ-12"), "小明 指派了任务 PROJ-12");
        assert!(s.contains("PROJ-12"));
        assert!(s.contains("指派"));
    }

    #[test]
    fn subject_truncates_long_summary_for_risk_alert() {
        let long = "x".repeat(400);
        let s = subject_of(KIND_RISK_ALERT, None, &long);
        assert!(s.len() <= 200, "subject 不得超过 200 字符");
    }

    #[test]
    fn body_includes_link_when_base_and_task_present() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap();
        let html = body_of(KIND_ASSIGNED, Some("PROJ"), Some("PROJ-12"), None, "指派", &now, Some("https://pj.example.com"));
        assert!(html.contains("打开任务 PROJ-12"));
        assert!(html.contains("https://pj.example.com/tasks/PROJ-12"));
    }

    #[test]
    fn body_escapes_user_summary() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap();
        let html = body_of(KIND_COMMENTED, None, None, None, "a <b> & c", &now, None);
        assert!(html.contains("a &lt;b&gt; &amp; c"));
        assert!(!html.contains("<b>"));
    }

    #[test]
    fn unblocked_kind_has_its_own_title_not_the_generic_fallback() {
        // ⚠️ 漏加 `title_of` 分支时会落到 `_ => "[朴捷] 通知：…"` 兜底（且 summary 被截到 30 字）
        //    —— 这条断言就是防那个静默降级。
        let s = subject_of(KIND_UNBLOCKED, Some("PROJ-12"), "小明 完成了 PROJ-1：PROJ-12 的前置已清，可以开工了");
        assert!(s.contains("PROJ-12"), "标题要带任务号：{s}");
        assert!(s.contains("开工"), "要走 unblocked 专属文案：{s}");
        assert!(!s.contains("通知："), "不能落到通用兜底：{s}");
    }

    #[test]
    fn new_non_task_kinds_do_not_fall_back_to_generic_title() {
        // ⚠️ 这些 kind 都没有 task_key。漏加 title_of 分支 ⇒ 落到「[朴捷] 通知：…」兜底。
        for kind in [
            KIND_DOC_MENTIONED,
            KIND_DOC_ANNOTATED,
            KIND_PERIOD_STARTED,
            KIND_PERIOD_CLOSED,
            KIND_PERIOD_CLOSE_SUGGESTED,
            KIND_MILESTONE_REACHED,
            KIND_MILESTONE_DUE,
            KIND_PROJECT_ADDED,
        ] {
            let s = subject_of(kind, None, "张三 开启了周期「2026 Q4」，本周期共 5 个任务");
            assert!(!s.contains("通知："), "{kind} 落到了通用兜底：{s}");
            assert!(s.starts_with("[朴捷] "), "{kind} 主题前缀不对：{s}");
        }
    }

    #[test]
    fn updated_and_deferred_keep_the_task_key_in_title() {
        let s = subject_of(KIND_UPDATED, Some("PROJ-12"), "张三 改了 PROJ-12「标题」的 截止日期");
        assert!(s.contains("PROJ-12"), "{s}");
        assert!(!s.contains("通知："), "{s}");
        let d = subject_of(KIND_DEFERRED, Some("PROJ-12"), "张三 把 PROJ-12「标题」顺延到了周期「Q5」");
        assert!(d.contains("PROJ-12"), "{d}");
        assert!(!d.contains("通知："), "{d}");
    }

    #[test]
    fn body_falls_back_to_project_link_when_no_task_and_no_doc() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 10, 11, 9, 0, 0).unwrap();
        let html = body_of(KIND_MILESTONE_DUE, Some("PROJ"), None, None, "里程碑「V1」到期", &now, Some("https://pj.example.com"));
        assert!(html.contains("打开项目"), "{html}");
        assert!(html.contains("https://pj.example.com/projects/PROJ"), "{html}");
    }

    #[test]
    fn body_no_link_when_no_task() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap();
        let html = body_of(KIND_STATUS_CHANGED, None, None, None, "状态变更", &now, Some("https://pj.example.com"));
        assert!(!html.contains("打开任务"));
    }
}
