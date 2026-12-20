//! MCP prompts 能力：把 skills/ 目录的角色技能包下发给 agent (docs/17 §3.2)。
//!
//! skill 正文构建期 include_str! 嵌入二进制 (延续无状态无 DB 原则)；
//! frontmatter (name/description) 启动时解析为 prompts/list 元数据。

use serde_json::{Value, json};

/// initialize 响应的 instructions 字段：每次连接自动注入的硬约束清单。
/// 这是注入 agent system prompt 的主通道；`prompts/get` 是另一条可主动取的通道,
/// 里面是「从哪开始」的导航 (skills/global-rules.md), 不复述这里任何一条。
///
/// 正文在 `skills/instructions.md`——**同一份文件**既拿来注入, 又由后端
/// `/agent-skills` 下发给「接入指南」供人复制。手动粘贴的客户端收不到 initialize,
/// 只复制 global-rules 的话 5 条硬约束一条不剩; 拆成 Rust 常量和 md 两份必然漂移。
///
/// ⚠️ **这里只放硬约束**——不照做就会被后端拒、或会写错对象。凡是某个工具的描述里
/// 已经写清楚的 (字段名、必填、取值枚举、409 的语义), 这里一律不重复:
/// 同一件事写两版, 模型两边都看到, 只会挑其中一版执行。
pub fn instructions() -> &'static str {
    parse_frontmatter(include_str!("../skills/instructions.md")).1
}

const PROJECT_KEY_ARG: &str = "project_key";

struct PromptDef {
    /// prompts/get 用的名字 (frontmatter 的 name)
    name: &'static str,
    /// 完整源文本 (含 frontmatter)
    src: &'static str,
}

const PROMPTS: &[PromptDef] = &[
    // 名字与文件 frontmatter 的 name 一致: 铁律第 5 条按 `global-rules` 指路,
    // 这里原来叫 `onboarding` ⇒ agent 拿着铁律里的名字来取, 取不到。
    PromptDef {
        name: "global-rules",
        src: include_str!("../skills/global-rules.md"),
    },
    PromptDef {
        name: "role-pm",
        src: include_str!("../skills/role-pm.md"),
    },
    PromptDef {
        name: "role-eng-manager",
        src: include_str!("../skills/role-eng-manager.md"),
    },
    PromptDef {
        name: "role-dev",
        src: include_str!("../skills/role-dev.md"),
    },
    PromptDef {
        name: "role-product",
        src: include_str!("../skills/role-product.md"),
    },
    PromptDef {
        name: "role-qa",
        src: include_str!("../skills/role-qa.md"),
    },
];

/// 解析 frontmatter, 返回 (description, 正文)。无 frontmatter 时正文为全文。
fn parse_frontmatter(src: &str) -> (String, &str) {
    let Some(rest) = src.strip_prefix("---\n") else {
        return (String::new(), src);
    };
    let Some(end) = rest.find("\n---\n") else {
        return (String::new(), src);
    };
    let mut description = String::new();
    for line in rest[..end].lines() {
        if let Some(v) = line.strip_prefix("description:") {
            description = v.trim().to_owned();
        }
    }
    (description, rest[end + 5..].trim_start_matches('\n'))
}

/// prompts/list：5 个角色 prompt + 1 个 global-rules, 元数据来自 frontmatter。
pub fn list() -> Value {
    let prompts: Vec<Value> = PROMPTS
        .iter()
        .map(|p| {
            let (description, _) = parse_frontmatter(p.src);
            json!({
                "name": p.name,
                "description": description,
                "arguments": [{
                    "name": PROJECT_KEY_ARG,
                    "description": "项目标识 (如 PROJ)，传入后替换正文 {{project_key}} 占位符",
                    "required": false
                }]
            })
        })
        .collect();
    json!({ "prompts": prompts })
}

/// prompts/get：返回 skill 全文 (去掉 frontmatter)；传了 project_key 则替换占位符。
pub fn get(params: &Value) -> Result<Value, String> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing prompt name".to_owned())?;
    let def = PROMPTS
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("unknown prompt: {name}"))?;

    let (description, body) = parse_frontmatter(def.src);
    let mut text = body.to_owned();
    if let Some(project_key) = params
        .get("arguments")
        .and_then(|a| a.get(PROJECT_KEY_ARG))
        .and_then(|v| v.as_str())
    {
        text = text.replace("{{project_key}}", project_key);
    }

    Ok(json!({
        "description": description,
        "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_returns_all_prompts_with_metadata() {
        let v = list();
        let prompts = v["prompts"].as_array().unwrap();
        assert_eq!(prompts.len(), 6);
        for p in prompts {
            assert!(p["name"].is_string());
            assert!(!p["description"].as_str().unwrap().is_empty());
            assert_eq!(p["arguments"][0]["name"], PROJECT_KEY_ARG);
            assert_eq!(p["arguments"][0]["required"], false);
        }
    }

    #[test]
    fn get_returns_body_without_frontmatter() {
        let v = get(&json!({ "name": "role-dev" })).unwrap();
        let text = v["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.starts_with("# 研发"));
        assert!(!text.contains("name: role-dev"));
        assert!(text.contains("{{project_key}}"));
    }

    /// 注入的就是 `skills/instructions.md` 的正文：frontmatter 剥干净、7 条都在。
    /// 同一份文件还由后端 `/agent-skills` 下发给「接入指南」供人复制，坏了是两条通道一起坏。
    #[test]
    fn instructions_come_from_the_skill_file() {
        let text = instructions();
        assert!(!text.contains("name: instructions"), "frontmatter 没剥掉：{text}");
        assert!(text.starts_with("# 朴捷 操作铁律"), "{text}");
        for n in 1..=7 {
            assert!(text.contains(&format!("\n{n}. ")), "缺第 {n} 条：{text}");
        }
        assert!(!text.contains("\n8. "), "多出一条，铁律该是 7 条：{text}");
    }

    /// 名字对不上就是死指针：铁律第 5 条按 `global-rules` 指路，这个名字必须取得到。
    /// 原来这里叫 `onboarding`、frontmatter 叫 `global-rules`，两边都不报错。
    #[test]
    fn every_prompt_name_is_fetchable() {
        let v = list();
        let names: Vec<&str> = v["prompts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["global-rules", "role-pm", "role-eng-manager", "role-dev", "role-product", "role-qa"]);
        for name in names {
            assert!(get(&json!({ "name": name })).is_ok(), "{name} 列得出来却取不到");
        }
    }

    #[test]
    fn get_replaces_project_key_placeholder() {
        let v = get(&json!({ "name": "role-pm", "arguments": { "project_key": "PROJ" } })).unwrap();
        let text = v["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.contains("项目标识：`PROJ`"));
        assert!(!text.contains("{{project_key}}"));
    }

    #[test]
    fn get_rejects_unknown_name() {
        assert!(get(&json!({ "name": "role-boss" })).is_err());
        assert!(get(&json!({})).is_err());
    }
}
