//! 跨模块的微型工具函数。

/// 字节串转小写十六进制(sha2 0.11 的摘要不再实现 LowerHex)。
/// auth 的 jti 哈希、webhooks 的签名、storage/attachments 的分片校验共用此实现。
pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
        hex.push_str(&format!("{byte:02x}"));
        hex
    })
}

/// LIKE 子串匹配的模式串:转义 `\`、`%`、`_` 后整体小写化,配合 `LOWER(col) LIKE ?`
/// 做大小写不敏感匹配。转义符用 PG 默认的反斜杠(LIKE 无 ESCAPE 子句时的默认行为),
/// 模式串走绑定参数下发,不涉及 SQL 字面量转义。全局搜索(search)与文档全文(wiki::search)共用。
pub fn like_pattern(keyword: &str) -> String {
    let mut out = String::with_capacity(keyword.len() + 2);
    out.push('%');
    for ch in keyword.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.extend(ch.to_lowercase());
    }
    out.push('%');
    out
}

/// 关键字上下文片段:以关键字首次出现处(大小写不敏感)为中心,前后各取 40 字符,
/// 截断处补省略号;找不到关键字时退化为前 80 字符。按 char 处理,中文安全。
pub fn snippet_around(haystack: &str, keyword: &str) -> String {
    let lower = haystack.to_lowercase();
    let kwl = keyword.to_lowercase();
    let chars: Vec<char> = haystack.chars().collect();
    let Some(byte_pos) = lower.find(&kwl) else {
        return chars.iter().take(80).collect();
    };
    let char_pos = lower[..byte_pos].chars().count();
    let kw_len = kwl.chars().count();
    let start = char_pos.saturating_sub(40);
    let end = (char_pos + kw_len + 40).min(chars.len());
    let mut s = String::new();
    if start > 0 {
        s.push('…');
    }
    s.extend(chars[start..end].iter());
    if end < chars.len() {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_pattern_escapes_wildcards() {
        // 用户输入的 % 和 _ 必须降级为字面量,反斜杠自身也要转义
        assert_eq!(like_pattern("100%"), "%100\\%%");
        assert_eq!(like_pattern("a_b\\c"), "%a\\_b\\\\c%");
        // 大小写折叠
        assert_eq!(like_pattern("Proj-1"), "%proj-1%");
    }

    #[test]
    fn snippet_around_centers_keyword() {
        let hay = format!("{}关键字{}", "前".repeat(50), "后".repeat(50));
        let s = snippet_around(&hay, "关键字");
        assert!(s.starts_with('…') && s.ends_with('…'));
        assert!(s.contains("关键字"));
        assert_eq!(s.chars().count(), 1 + 40 + 3 + 40 + 1);
    }

    #[test]
    fn snippet_around_fallback_and_case() {
        // 找不到:前 80 字符,无省略号
        let hay = "字".repeat(100);
        assert_eq!(snippet_around(&hay, "没有").chars().count(), 80);
        // 大小写不敏感命中
        assert!(snippet_around("Hello World", "hello").starts_with("Hello"));
    }
}
