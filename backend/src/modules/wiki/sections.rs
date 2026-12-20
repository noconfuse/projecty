//! 文档「固定小节」的解析与判空。
//!
//! 交接单靠它判断「交付内容 / 评审结果」填没填（见 `modules/handovers/service.rs`）。
//! 这里**只做纯文本处理**，不碰数据库，方便单测。
//!
//! ⚠️ 判空**不能简单 `trim()`** —— 空文档的 markdown 是 `'<br />\n\n'`，
//!    trim 完还剩 `<br />`。必须剔掉空白与 `<br>` 的各种变体。

/// 交接单：交付方填的小节
pub const HANDOVER_DELIVERY_SECTION: &str = "交付内容";
/// 交接单：评审方填的小节
pub const HANDOVER_REVIEW_SECTION: &str = "评审结果";

/// ATX 标题（`# 标题`）：返回 `(层级, 标题文本)`。缩进超过 3 空格、`#` 后不跟空格的不算。
fn heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    // `#标题` 不是标题（CommonMark：`#` 后要跟空格，或整行只有 `#`）
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim();
    Some((hashes, text))
}

/// 取标题文本等于 `title` 的那个小节的正文（到下一个「同级或更高级」标题为止）。
///
/// 小节内部的更深标题（如 H3）不会截断它。找不到该小节返回 `None`。
pub fn section_body<'a>(markdown: &'a str, title: &str) -> Option<&'a str> {
    let want = title.trim();
    let mut start: Option<usize> = None;
    let mut level = 0usize;
    let mut offset = 0usize;
    for line in markdown.split_inclusive('\n') {
        if let Some((h, text)) = heading(line.trim_end_matches(|c| c == '\n' || c == '\r')) {
            match start {
                Some(s) if h <= level => return Some(&markdown[s..offset]),
                Some(_) => {}
                None if text == want => {
                    start = Some(offset + line.len());
                    level = h;
                }
                None => {}
            }
        }
        offset += line.len();
    }
    start.map(|s| &markdown[s..])
}

/// 文本是否「看起来是空的」：剔掉空白、`<br>` 各种写法、`&nbsp;`、零宽字符后没有字符。
pub fn is_blank(text: &str) -> bool {
    let stripped = text.to_ascii_lowercase().replace("<br />", "").replace("<br/>", "").replace("<br>", "").replace("&nbsp;", "");
    stripped.chars().all(|c| c.is_whitespace() || matches!(c, '\u{200b}' | '\u{feff}'))
}

/// 小节存在且正文非空。
pub fn is_section_filled(markdown: &str, title: &str) -> bool {
    section_body(markdown, title).is_some_and(|body| !is_blank(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = "> 交付方填「交付内容」，评审方填「评审结果」；两半都填齐，任务才能流转。\n\n## 交付内容\n\n## 评审结果\n";

    #[test]
    fn template_sections_are_both_empty() {
        // 模板里两个小节都空 —— 门槛判据靠的就是这个
        assert!(!is_section_filled(TEMPLATE, HANDOVER_DELIVERY_SECTION));
        assert!(!is_section_filled(TEMPLATE, HANDOVER_REVIEW_SECTION));
    }

    #[test]
    fn blockquote_note_is_not_counted_as_section_body() {
        // 开头的引用块在第一个标题之前 ⇒ 不算任何小节的正文
        assert!(!is_section_filled(TEMPLATE, HANDOVER_DELIVERY_SECTION));
    }

    #[test]
    fn filled_delivery_does_not_leak_into_review() {
        let md = "## 交付内容\n\n把登录页重做了，见附件。\n\n## 评审结果\n";
        assert!(is_section_filled(md, HANDOVER_DELIVERY_SECTION));
        assert!(!is_section_filled(md, HANDOVER_REVIEW_SECTION));
    }

    #[test]
    fn both_filled() {
        let md = "## 交付内容\n\n做完了\n\n## 评审结果\n\n通过，质量不错\n";
        assert!(is_section_filled(md, HANDOVER_DELIVERY_SECTION));
        assert!(is_section_filled(md, HANDOVER_REVIEW_SECTION));
    }

    #[test]
    fn br_only_is_blank() {
        // ⚠️ 前车之鉴：空文档的 markdown 是 '<br />\n\n'，trim 完还剩 '<br />'
        let md = "## 交付内容\n\n<br />\n\n## 评审结果\n\n<br/>\n<br>\n";
        assert!(!is_section_filled(md, HANDOVER_DELIVERY_SECTION));
        assert!(!is_section_filled(md, HANDOVER_REVIEW_SECTION));
    }

    #[test]
    fn deeper_heading_does_not_end_the_section() {
        let md = "## 交付内容\n\n### 附：截图\n\n图 1\n\n## 评审结果\n\n过了\n";
        assert!(is_section_filled(md, HANDOVER_DELIVERY_SECTION));
        assert_eq!(section_body(md, HANDOVER_DELIVERY_SECTION).unwrap().trim(), "### 附：截图\n\n图 1");
        assert!(is_section_filled(md, HANDOVER_REVIEW_SECTION));
    }

    #[test]
    fn last_section_runs_to_end_of_document() {
        let md = "## 交付内容\n\n甲\n\n## 评审结果\n\n乙";
        assert_eq!(section_body(md, HANDOVER_REVIEW_SECTION).unwrap().trim(), "乙");
    }

    #[test]
    fn missing_section_is_none() {
        let md = "# 随便\n\n正文\n";
        assert!(section_body(md, HANDOVER_DELIVERY_SECTION).is_none());
        assert!(!is_section_filled(md, HANDOVER_DELIVERY_SECTION));
    }

    #[test]
    fn heading_text_must_match_exactly() {
        // 「交付内容说明」不是「交付内容」
        let md = "## 交付内容说明\n\n有内容\n";
        assert!(section_body(md, HANDOVER_DELIVERY_SECTION).is_none());
    }

    #[test]
    fn crlf_and_trailing_hashes_are_tolerated() {
        let md = "## 交付内容 ##\r\n\r\n完成\r\n\r\n## 评审结果\r\n\r\n通过\r\n";
        assert!(is_section_filled(md, HANDOVER_DELIVERY_SECTION));
        assert!(is_section_filled(md, HANDOVER_REVIEW_SECTION));
    }

    #[test]
    fn hash_without_space_is_not_a_heading() {
        let md = "##交付内容\n\n这行不是标题\n";
        assert!(section_body(md, HANDOVER_DELIVERY_SECTION).is_none());
    }
}
