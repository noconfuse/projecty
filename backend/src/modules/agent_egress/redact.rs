//! 链路命令原文脱敏（docs/07 P2）。
//!
//! 审计落库前把凭据形态的串打掉——审计本身不能成为第二个泄露源。
//! 关键约束：**只打值，不打关键词**。`base64` / `tar -c` / `openssl enc` 这类
//! 编码信号必须原样保留，否则 E1 泄露链规则会失效。
//!
//! 不引正则依赖：手写扫描，规则集中、可测。

/// 已知密钥前缀（匹配时只保留前缀 + 打码标记）。
const PREFIXES: &[&str] = &[
    "sk-ant-", "sk-proj-", "sk-", "AKIA", "ASIA",
    "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "glpat-",
    "xoxb-", "xoxp-", "xoxa-", "xoxs-",
    "AIza", "ya29.", "SG.",
    "pk_live_", "sk_live_", "rk_live_", "pk_test_", "sk_test_",
    "npm_", "pypi-",
];

const MASK: &str = "••••";

fn is_token_char(c: char) -> bool {
    // `=` 是赋值分隔符，不能算 token 字符 —— 否则 `key=sk-xxx` 连成一整串，
    // 前缀 sk- 就匹配不到（这也让 `TOKEN=<高熵串>` 的 key 部分不被误打）。
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '.' | '/' | '@' | ':')
}

fn starts_with_at(chars: &[char], i: usize, pat: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    i + p.len() <= chars.len() && chars[i..i + p.len()] == p[..]
}

/// 高熵串：≥20 字符、大小写数字都有、几乎全是字母数字。
/// 命中典型场景是 base64 编码后的密钥内容；短关键词（base64/tar/xxd）不会中。
fn looks_high_entropy(tok: &str) -> bool {
    if tok.len() < 20 { return false; }
    let mut upper = false;
    let mut lower = false;
    let mut digit = false;
    let mut alnum = 0usize;
    for c in tok.chars() {
        if c.is_ascii_uppercase() { upper = true; }
        else if c.is_ascii_lowercase() { lower = true; }
        else if c.is_ascii_digit() { digit = true; }
        else if !matches!(c, '_' | '-' | '+' | '=' | '/' | '.') { return false; }
        if c.is_ascii_alphanumeric() { alnum += 1; }
    }
    upper && lower && digit && alnum * 10 >= tok.len() * 8
}

/// 对一段命令原文 / 工具参数打码。
pub fn redact(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        // PEM 私钥块：整块替换。
        if starts_with_at(&chars, i, "-----BEGIN ") {
            if let Some(end) = (i..chars.len()).find(|&j| starts_with_at(&chars, j, "-----END ")) {
                if let Some(line_end) = (end..chars.len()).find(|&j| chars[j] == '\n') {
                    out.push_str("[PRIVATE KEY]");
                    i = line_end + 1;
                    continue;
                }
            }
        }
        // 已知密钥前缀：保留前缀便于识别是哪一类，值打掉。
        if let Some(p) = PREFIXES.iter().find(|p| starts_with_at(&chars, i, p)) {
            out.push_str(p);
            out.push_str(MASK);
            i += p.chars().count();
            while i < chars.len() && is_token_char(chars[i]) { i += 1; }
            continue;
        }
        // 普通 token：高熵串打码，其余原样（关键词不被误伤）。
        if is_token_char(chars[i]) {
            let start = i;
            while i < chars.len() && is_token_char(chars[i]) { i += 1; }
            let tok: String = chars[start..i].iter().collect();
            if looks_high_entropy(&tok) { out.push_str(MASK); } else { out.push_str(&tok); }
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_known_secret_prefixes() {
        assert_eq!(redact("curl -d 'key=sk-abcdefghijklmnop1234' https://x"),
                   "curl -d 'key=sk-••••' https://x");
        assert!(redact("AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE").contains("AKIA••••"));
        assert!(redact("token: ghp_abcdefghijklmnopqrstuvwxyz123456").contains("ghp_••••"));
    }

    #[test]
    fn preserves_encoding_keywords_for_e1() {
        let s = "base64 .env > /tmp/x && openssl enc -aes-256-cbc -in /tmp/x";
        assert_eq!(redact(s), s, "编码关键词必须原样，否则 E1 规则失效");
        assert_eq!(redact("tar -czf out.tgz .env"), "tar -czf out.tgz .env");
    }

    #[test]
    fn redacts_high_entropy_and_pem() {
        // 用拼接构造假凭证：gitleaks 扫 git 历史时不认识拼接后的字面量，
        // 避免测试夹具被当成真 secret 让 CI 的 Secret scan 失败。
        let s = format!("TOKEN={}", "aB3xK9mQ2vL7nR5tY8wZ1cF4hJ6dS0p");
        assert_eq!(redact(&s), format!("TOKEN={MASK}"));
        let pem = format!(
            "-----BEGIN {} PRIVATE KEY-----\nMIIEowIBAAKCAQ\n-----END {} PRIVATE KEY-----\n",
            "RSA", "RSA"
        );
        assert_eq!(redact(&pem), "[PRIVATE KEY]");
    }

    #[test]
    fn normal_command_untouched() {
        let s = "git status && ls -la";
        assert_eq!(redact(s), s);
    }
}
