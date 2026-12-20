//! Markdown 解析:pulldown-cmark 事件流 → 简化的 AST 结构(content_ast JSONB)。
//! 这是 wiki_crdt 真源的单向派生视图,用于列表预览、搜索索引、版本快照。

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};

pub fn parse_markdown(source: &str) -> Value {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);

    let mut blocks: Vec<Value> = Vec::new();
    let mut current_text = String::new();
    let mut list_items: Vec<Value> = Vec::new();
    let mut list_ordered = false;
    let mut in_heading = false;
    let mut in_paragraph = false;
    let mut in_blockquote = false;
    let mut in_codeblock = false;
    let mut in_item = false;

    for event in Parser::new_ext(source, opts) {
        match event {
            Event::Start(tag) => match &tag {
                Tag::Heading { level, .. } => {
                    in_heading = true;
                    let lvl = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    current_text.clear();
                    blocks.push(json!({"type":"heading","level":lvl,"text":""}));
                }
                Tag::Paragraph => {
                    in_paragraph = true;
                    current_text.clear();
                }
                Tag::BlockQuote(_) => {
                    in_blockquote = true;
                    current_text.clear();
                }
                Tag::CodeBlock(_) => {
                    in_codeblock = true;
                    current_text.clear();
                }
                Tag::List(ordered) => {
                    list_ordered = ordered.is_some();
                    list_items.clear();
                }
                Tag::Item => {
                    in_item = true;
                    current_text.clear();
                }
                _ => {}
            },
            Event::End(tag_end) => match &tag_end {
                TagEnd::Heading(_) => {
                    in_heading = false;
                    if let Some(last) = blocks.last_mut()
                        && let Some(map) = last.as_object_mut()
                    {
                        map.insert("text".into(), Value::String(std::mem::take(&mut current_text)));
                    }
                }
                TagEnd::Paragraph => {
                    in_paragraph = false;
                    blocks.push(json!({"type":"paragraph","text": std::mem::take(&mut current_text)}));
                }
                TagEnd::BlockQuote(_) => {
                    in_blockquote = false;
                    blocks.push(json!({"type":"blockquote","text": std::mem::take(&mut current_text)}));
                }
                TagEnd::CodeBlock => {
                    in_codeblock = false;
                    blocks.push(json!({"type":"code_block","content": std::mem::take(&mut current_text)}));
                }
                TagEnd::List(_) => {
                    blocks.push(json!({
                        "type": if list_ordered { "ordered_list" } else { "unordered_list" },
                        "items": Value::Array(std::mem::take(&mut list_items))
                    }));
                }
                TagEnd::Item => {
                    in_item = false;
                    list_items.push(Value::String(std::mem::take(&mut current_text)));
                }
                _ => {}
            },
            Event::Text(text) if (in_heading || in_paragraph || in_blockquote || in_codeblock || in_item) => {
                current_text.push_str(&text);
            }
            Event::Code(text) if (in_paragraph || in_blockquote || in_item || in_codeblock) => {
                current_text.push_str(&text);
            }
            Event::SoftBreak if (in_heading || in_paragraph || in_blockquote) => {
                current_text.push(' ');
            }
            Event::HardBreak | Event::Rule => {}
            _ => {}
        }
    }

    Value::Array(blocks)
}

/// 从 AST 提取纯文本(用于搜索)
pub fn extract_plain_text(ast: &Value) -> String {
    let mut out = String::new();
    if let Some(arr) = ast.as_array() {
        for block in arr {
            if let Some(obj) = block.as_object() {
                if let Some(s) = obj.get("text").and_then(|v| v.as_str()) {
                    out.push_str(s);
                    out.push(' ');
                }
                if let Some(s) = obj.get("content").and_then(|v| v.as_str()) {
                    out.push_str(s);
                    out.push(' ');
                }
                if let Some(items) = obj.get("items").and_then(|v| v.as_array()) {
                    for item in items {
                        if let Some(s) = item.as_str() {
                            out.push_str(s);
                            out.push(' ');
                        }
                    }
                }
            }
        }
    }
    out.trim().to_string()
}
