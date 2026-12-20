//! markdown → ProseMirror XmlFragment 转换器（方案 B3 的核心）。
//!
//! 背景：Y.Doc 里 [`PM_ROOT`]（prosemirror XmlFragment）是编辑器唯一真源，
//! [`MD_ROOT`]（content Y.Text）只是前端单向维护的 markdown 镜像（PM→MD，
//! 见 WikiEditor 的 markdownUpdated 回调）。agent 经 CRDT 通道写镜像后，
//! 本模块在**同一 yrs 事务**内把镜像变更同步回 PM_ROOT——在线编辑器实时可见，
//! 且只动变化区块，不覆盖人类并发编辑。
//!
//! 转换粒度 = 顶层 block 区间替换（内容级前后缀匹配）：
//!   1. before/after 分别解析为顶层 block 序列（pulldown-cmark 普通迭代）；
//!   2. 按 PmNode 内容相等求未变前缀块数 p 与未变后缀块数 q；
//!   3. 校验 PM_ROOT 顶层子节点与 block 序列首尾对齐（tag 级）；
//!   4. 对齐 → 仅替换 PM 子节点 [p, m-q) 为 after-blocks [p, n-q)，
//!      未变前后缀的兄弟子树 identity（BranchID）保持稳定；
//!      对不齐 → 降级全量重建（warn 日志）。
//!
//! 输出结构遵循 y-prosemirror 序列化约定（sync-plugin.js）：
//!   PM node → Y.XmlElement（tag = node.type.name，attrs 逐 key 设置，null 跳过）；
//!   文本   → Y.XmlText，marks 写作 delta attributes {mark名: mark attrs}；
//!   连续同 marks 文本合并为一个 delta entry。
//!
//! schema 依据 frontend 实际打包源码（milkdown preset-commonmark/gfm + Crepe
//! + WikiEditor 的 imageBlockSchemaOverride）。mention/docLink/attachment 是
//! link mark 不是独立节点，chip/annotation 是 decoration，都不会出现在
//! agent 生成的 markdown 里。任务列表的 checked 状态不在 schema 内（前端也不
//! 持久化），TaskListMarker 直接忽略。

use std::collections::HashMap;
use std::sync::Arc;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use tracing::{debug, warn};
use yrs::types::xml::{XmlDeltaPrelim, XmlFragment as _, XmlIn, XmlOut, XmlTextPrelim};
use yrs::types::{Attrs, Delta};
use yrs::{Any, In, ReadTxn, TransactionMut, Xml as _, XmlElementPrelim, XmlFragmentRef};

/// 同步结果（给 collab 侧记日志/指标用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOutcome {
    /// 镜像无实际变化。
    Noop,
    /// 局部替换成功。
    Partial,
    /// 全量（初始化 / 清空 / 对齐失败降级重建）。
    Full,
}

/// 把 agent 对 markdown 镜像的一次变更（before → after）同步进 PM_ROOT。
///
/// 必须在持有写事务的上下文调用；调用方负责保证 before/after 是**同一事务内**
/// apply_update 前后取到的镜像文本（见 collab 主循环）。
pub fn sync_pm_from_markdown(trx: &mut TransactionMut, frag: &XmlFragmentRef, before: &str, after: &str) -> SyncOutcome {
    if before == after {
        return SyncOutcome::Noop;
    }
    let bblocks = parse_top_blocks(before);
    let ablocks = parse_top_blocks(after);
    let m = frag.len(trx) as usize;
    let (mb, n) = (bblocks.len(), ablocks.len());

    // 空真源：全量初始化（等价前端 syncAndSeed 的空 frag 分支）。
    if m == 0 {
        for b in &ablocks {
            append_node(trx, frag, b);
        }
        debug!(blocks = n, "md_to_pm: PM_ROOT 空,全量初始化");
        return SyncOutcome::Full;
    }
    // agent 清空全文。
    if n == 0 {
        frag.remove_range(trx, 0, m as u32);
        debug!("md_to_pm: 镜像已清空,PM_ROOT 同步清空");
        return SyncOutcome::Full;
    }

    // 前后缀未变 block 数（PmNode 内容级相等,与字节偏移无关——纯插入/纯删除/
    // block 合并拆分都能正确定位）。未变前缀 [0, p) 与未变后缀 [n-q, n) 对应
    // PM_ROOT 的 [0, p) 与 [m-q, m),中间才是要替换的区间。
    let mut p = 0;
    while p < mb && p < n && bblocks[p] == ablocks[p] {
        p += 1;
    }
    let mut q = 0;
    while q < mb - p && q < n - p && bblocks[mb - 1 - q] == ablocks[n - 1 - q] {
        q += 1;
    }
    if p == mb && p == n {
        // 文本变了但 block 结构等价（如尾部空行差异）:无需动 PM。
        return SyncOutcome::Noop;
    }

    // 对齐校验:未变前后缀在 PM_ROOT 里必须是 tag 一致的对应子节点;
    // 对不齐说明 PM_ROOT 与镜像已漂移(如 markdown 无法表达的节点),降级全量。
    let aligned = m >= p + q
        && ablocks[..p].iter().enumerate().all(|(k, b)| child_tag(trx, frag, k as u32) == Some(b.tag()))
        && ablocks[n - q..].iter().enumerate().all(|(k, b)| child_tag(trx, frag, (m - q + k) as u32) == Some(b.tag()));

    if !aligned {
        warn!(
            pm_children = m,
            md_blocks = n,
            prefix = p,
            suffix = q,
            "md_to_pm: 顶层 block 与 PM_ROOT 对不齐,降级全量重建(在线人类光标可能丢失)"
        );
        frag.remove_range(trx, 0, m as u32);
        for b in &ablocks {
            append_node(trx, frag, b);
        }
        return SyncOutcome::Full;
    }

    let old_end = m - q;
    if old_end > p {
        frag.remove_range(trx, p as u32, (old_end - p) as u32);
    }
    for (k, b) in ablocks[p..n - q].iter().enumerate() {
        insert_node_at(trx, frag, (p + k) as u32, b);
    }
    debug!(replaced = old_end - p, inserted = n - q - p, "md_to_pm: 局部替换完成");
    SyncOutcome::Partial
}

fn child_tag<T: ReadTxn>(trx: &T, frag: &XmlFragmentRef, index: u32) -> Option<String> {
    match frag.get(trx, index) {
        Some(XmlOut::Element(el)) => Some(el.tag().to_string()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 中间表示:PM 节点(仅覆盖 agent markdown 能产生的 schema 子集)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum PmNode {
    Element { name: String, attrs: Vec<(String, Any)>, children: Vec<PmNode> },
    Text { text: String, marks: Vec<(String, Any)> },
}

impl PmNode {
    /// 顶层对齐校验用的期望 tag（文本不会出现在顶层）。
    fn tag(&self) -> String {
        match self {
            PmNode::Element { name, .. } => name.clone(),
            PmNode::Text { .. } => String::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// 物化:PmNode → yrs XML（y-prosemirror 约定）
// ---------------------------------------------------------------------------

fn append_node<F: yrs::types::xml::XmlFragment>(trx: &mut TransactionMut, parent: &F, node: &PmNode) {
    let index = parent.len(trx);
    insert_node_at(trx, parent, index, node);
}

fn insert_node_at<F: yrs::types::xml::XmlFragment>(trx: &mut TransactionMut, parent: &F, index: u32, node: &PmNode) {
    match node {
        PmNode::Element { name, attrs, children } => {
            let el = parent.insert(trx, index, XmlElementPrelim::empty(name.as_str()));
            for (k, v) in attrs {
                el.insert_attribute(trx, k.as_str(), v.clone());
            }
            for c in children {
                append_node(trx, &el, c);
            }
        }
        PmNode::Text { text, marks } => {
            if text.is_empty() {
                return;
            }
            if marks.is_empty() {
                parent.insert(trx, index, XmlTextPrelim::new(text.as_str()));
            } else {
                let attrs: Attrs = marks.iter().map(|(k, v)| (Arc::from(k.as_str()), v.clone())).collect();
                let delta = XmlDeltaPrelim {
                    attributes: HashMap::new(),
                    delta: vec![Delta::Inserted(In::Any(Any::String(Arc::from(text.as_str()))), Some(Box::new(attrs)))],
                };
                parent.insert(trx, index, XmlIn::Text(delta));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 解析:markdown → 顶层 block 序列(pulldown-cmark 事件流)
// ---------------------------------------------------------------------------

fn parse_top_blocks(src: &str) -> Vec<PmNode> {
    let mut p = MdParser {
        stack: Vec::new(),
        marks: Vec::new(),
        blocks: Vec::new(),
    };
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    for event in Parser::new_ext(src, opts) {
        match event {
            Event::Start(tag) => p.on_start(tag),
            Event::End(tag) => p.on_end(tag),
            Event::Text(t) => p.on_text(&t),
            Event::Code(t) => {
                // inline code:当前 marks 之上叠加 inlineCode mark
                let mut marks = p.marks.clone();
                marks.push(("inlineCode".to_string(), empty_obj()));
                p.push_text(&t, &marks);
            }
            Event::InlineHtml(t) => p.emit_inline(PmNode::Element {
                name: "html".to_string(),
                attrs: vec![str_attr("value", t.as_ref())],
                children: Vec::new(),
            }),
            Event::Html(t) => p.on_html(&t),
            Event::SoftBreak => p.push_text("\n", &p.marks.clone()),
            Event::HardBreak => p.emit_inline(PmNode::Element {
                name: "hardbreak".to_string(),
                attrs: Vec::new(),
                children: Vec::new(),
            }),
            Event::Rule => {
                let node = PmNode::Element {
                    name: "hr".to_string(),
                    attrs: Vec::new(),
                    children: Vec::new(),
                };
                p.emit(node);
            }
            // 任务列表勾选状态不进 schema(见模块注释);脚注/数学(Latex 已关)忽略结构,文本自然流入。
            Event::TaskListMarker(_) | Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_) => {}
        }
    }
    p.blocks
}

#[derive(Debug)]
enum FrameKind {
    Normal,
    /// code_block:文本直接进 buf,无 marks
    Code,
    /// image:子文本进 buf 作为 alt
    Image {
        src: String,
        title: String,
    },
    /// 块级 html:收进 buf,收尾包成 paragraph[html]
    HtmlBlock,
    /// table:存列对齐方式,供 cell 取用
    Table {
        alignments: Vec<Alignment>,
    },
}

#[derive(Debug)]
struct Frame {
    name: String,
    attrs: Vec<(String, Any)>,
    children: Vec<PmNode>,
    kind: FrameKind,
    /// 文本缓冲(code_block 内容 / image alt / html 块源码)
    buf: String,
}

impl Frame {
    fn new(name: &str, attrs: Vec<(String, Any)>, kind: FrameKind) -> Self {
        Frame {
            name: name.to_string(),
            attrs,
            children: Vec::new(),
            kind,
            buf: String::new(),
        }
    }
}

struct MdParser {
    stack: Vec<Frame>,
    /// 活跃 marks(有序;值 = mark attrs 对象)
    marks: Vec<(String, Any)>,
    blocks: Vec<PmNode>,
}

impl MdParser {
    fn on_start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.push("paragraph", vec![], FrameKind::Normal),
            Tag::Heading { level, .. } => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.push("heading", vec![str_attr("id", ""), ("level".to_string(), Any::Number(level as f64))], FrameKind::Normal);
            }
            Tag::BlockQuote(_) => self.push("blockquote", vec![], FrameKind::Normal),
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info.trim().to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.push("code_block", vec![str_attr("language", &language)], FrameKind::Code);
            }
            Tag::HtmlBlock => self.push("paragraph", vec![], FrameKind::HtmlBlock),
            Tag::List(Some(first)) => self.push(
                "ordered_list",
                vec![("order".to_string(), Any::Number(first as f64)), ("spread".to_string(), Any::Bool(false))],
                FrameKind::Normal,
            ),
            Tag::List(None) => self.push("bullet_list", vec![], FrameKind::Normal),
            Tag::Item => {
                let ordered = matches!(self.stack.last(), Some(f) if f.name == "ordered_list");
                let (label, list_type) = if ordered { ("1.", "ordered") } else { ("•", "bullet") };
                self.push(
                    "list_item",
                    vec![str_attr("label", label), str_attr("listType", list_type), ("spread".to_string(), Any::Bool(true))],
                    FrameKind::Normal,
                );
            }
            Tag::Table(alignments) => self.push("table", vec![], FrameKind::Table { alignments }),
            Tag::TableHead => self.push("table_header_row", vec![], FrameKind::Normal),
            Tag::TableRow => self.push("table_row", vec![], FrameKind::Normal),
            Tag::TableCell => {
                let is_head = matches!(self.stack.last(), Some(f) if f.name == "table_header_row");
                let col = self.stack.last().map(|f| f.children.len()).unwrap_or(0);
                let alignments = self
                    .stack
                    .iter()
                    .rev()
                    .find_map(|f| match &f.kind {
                        FrameKind::Table { alignments } => Some(alignments.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let alignment = match alignments.get(col).copied().unwrap_or(Alignment::None) {
                    Alignment::Left => "left",
                    Alignment::Center => "center",
                    Alignment::Right => "right",
                    Alignment::None => "left",
                };
                let name = if is_head { "table_header" } else { "table_cell" };
                // colwidth 为 null,y-prosemirror 序列化时跳过,这里同样不写
                self.push(
                    name,
                    vec![("colspan".to_string(), Any::Number(1.0)), ("rowspan".to_string(), Any::Number(1.0)), str_attr("alignment", alignment)],
                    FrameKind::Normal,
                );
                // cell 内容恒为单个 paragraph(pulldown 在 cell 内不发 Paragraph 事件)
                self.push("paragraph", vec![], FrameKind::Normal);
            }
            Tag::Emphasis => self.marks.push(("emphasis".to_string(), empty_obj())),
            Tag::Strong => self.marks.push(("strong".to_string(), empty_obj())),
            Tag::Strikethrough => self.marks.push(("strike_through".to_string(), empty_obj())),
            Tag::Link { dest_url, title, .. } => {
                let mut map = HashMap::new();
                map.insert("href".to_string(), Any::String(Arc::from(dest_url.as_ref())));
                if !title.is_empty() {
                    map.insert("title".to_string(), Any::String(Arc::from(title.as_ref())));
                }
                self.marks.push(("link".to_string(), Any::Map(Arc::new(map))));
            }
            Tag::Image { dest_url, title, .. } => self.push(
                "image",
                vec![],
                FrameKind::Image {
                    src: dest_url.to_string(),
                    title: title.to_string(),
                },
            ),
            // 脚注/元数据/定义列表/上下标:不支持的结构忽略,内部文本自然流入当前块
            _ => {}
        }
    }

    fn on_end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.close_top(),
            TagEnd::Heading(_) => self.close_top(),
            TagEnd::BlockQuote(_) => self.close_top(),
            TagEnd::CodeBlock => {
                if let Some(f) = self.stack.pop() {
                    let children = if f.buf.is_empty() { Vec::new() } else { vec![PmNode::Text { text: f.buf, marks: Vec::new() }] };
                    self.emit(PmNode::Element {
                        name: f.name,
                        attrs: f.attrs,
                        children,
                    });
                }
            }
            TagEnd::HtmlBlock => {
                if let Some(f) = self.stack.pop() {
                    let value = f.buf.trim().to_string();
                    let children = if value.is_empty() {
                        Vec::new()
                    } else {
                        vec![PmNode::Element {
                            name: "html".to_string(),
                            attrs: vec![str_attr("value", &value)],
                            children: Vec::new(),
                        }]
                    };
                    self.emit(PmNode::Element {
                        name: f.name,
                        attrs: f.attrs,
                        children,
                    });
                }
            }
            TagEnd::List(_) => self.close_top(),
            TagEnd::Item => self.close_top(),
            TagEnd::Table => self.close_top(),
            TagEnd::TableHead => self.close_top(),
            TagEnd::TableRow => self.close_top(),
            TagEnd::TableCell => {
                self.close_top(); // 先收合成 paragraph
                self.close_top(); // 再收 table_cell / table_header
            }
            TagEnd::Emphasis => pop_mark(&mut self.marks, "emphasis"),
            TagEnd::Strong => pop_mark(&mut self.marks, "strong"),
            TagEnd::Strikethrough => pop_mark(&mut self.marks, "strike_through"),
            TagEnd::Link => pop_mark(&mut self.marks, "link"),
            TagEnd::Image => {
                if let Some(f) = self.stack.pop() {
                    if let FrameKind::Image { src, title } = f.kind {
                        self.emit_inline(PmNode::Element {
                            name: "image".to_string(),
                            attrs: vec![str_attr("src", &src), str_attr("alt", &f.buf), str_attr("title", &title)],
                            children: Vec::new(),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn on_text(&mut self, text: &str) {
        match self.stack.last_mut() {
            // code_block / image(alt) / html 块:文本进缓冲
            Some(f) if matches!(f.kind, FrameKind::Code | FrameKind::Image { .. } | FrameKind::HtmlBlock) => {
                f.buf.push_str(text);
            }
            _ => {
                let marks = self.marks.clone();
                self.push_text(text, &marks);
            }
        }
    }

    fn on_html(&mut self, text: &str) {
        match self.stack.last_mut() {
            Some(f) if matches!(f.kind, FrameKind::HtmlBlock) => f.buf.push_str(text),
            _ => self.emit_inline(PmNode::Element {
                name: "html".to_string(),
                attrs: vec![str_attr("value", text)],
                children: Vec::new(),
            }),
        }
    }

    fn push(&mut self, name: &str, attrs: Vec<(String, Any)>, kind: FrameKind) {
        self.stack.push(Frame::new(name, attrs, kind));
    }

    /// 收尾栈顶 frame 并 emit(顶层独立图片段落在此升格为 image-block)。
    fn close_top(&mut self) {
        let Some(f) = self.stack.pop() else { return };
        let mut children = f.children;
        // 紧凑列表的 item 不发 Paragraph 事件,inline 内容会直达 list_item;
        // 而 schema 要求 list_item 的内容是 paragraph block*,这里把连续
        // inline 子节点包进 paragraph(嵌套列表等块级子节点保持原位)。
        if f.name == "list_item" {
            children = wrap_inline_runs(children);
        }
        let mut node = PmNode::Element {
            name: f.name,
            attrs: f.attrs,
            children,
        };
        // 顶层独立图片段落 → image-block(对应前端 imageBlockSchemaOverride 的
        // toMarkdown:独立成段的 image paragraph)。嵌套场景(list/table/blockquote)
        // 不升格,避免违反父级 content 约束。
        if self.stack.is_empty() {
            if let PmNode::Element { name, children, .. } = &node {
                if name == "paragraph" && children.len() == 1 {
                    if let PmNode::Element { name: cn, attrs: cattrs, .. } = &children[0] {
                        if cn == "image" {
                            let get = |key: &str| {
                                cattrs
                                    .iter()
                                    .find(|(k, _)| k == key)
                                    .and_then(|(_, v)| match v {
                                        Any::String(s) => Some(s.to_string()),
                                        _ => None,
                                    })
                                    .unwrap_or_default()
                            };
                            node = PmNode::Element {
                                name: "image-block".to_string(),
                                attrs: vec![
                                    str_attr("src", &get("src")),
                                    str_attr("caption", &get("title")),
                                    ("ratio".to_string(), Any::Number(1.0)),
                                    str_attr("alt", &get("alt")),
                                ],
                                children: Vec::new(),
                            };
                        }
                    }
                }
            }
        }
        self.emit(node);
    }

    /// 节点落地:栈非空 → 进父 frame children;栈空 → 成为顶层 block。
    fn emit(&mut self, node: PmNode) {
        if let Some(top) = self.stack.last_mut() {
            top.children.push(node);
        } else {
            self.blocks.push(node);
        }
    }

    /// inline 节点(image/hardbreak/html)落地:顶层游离 inline 节点包一层 paragraph。
    fn emit_inline(&mut self, node: PmNode) {
        if let Some(top) = self.stack.last_mut() {
            top.children.push(node);
        } else {
            self.blocks.push(PmNode::Element {
                name: "paragraph".to_string(),
                attrs: Vec::new(),
                children: vec![node],
            });
        }
    }

    /// 文本落地,相邻同 marks 合并(对应 y-prosemirror 的连续 text 合并为一个 XmlText)。
    fn push_text(&mut self, text: &str, marks: &[(String, Any)]) {
        if text.is_empty() {
            return;
        }
        let Some(top) = self.stack.last_mut() else { return };
        if let Some(PmNode::Text { text: t, marks: m }) = top.children.last_mut() {
            if *m == marks {
                t.push_str(text);
                return;
            }
        }
        top.children.push(PmNode::Text {
            text: text.to_string(),
            marks: marks.to_vec(),
        });
    }
}

/// inline 节点判定:list_item 内需要包 paragraph 的对象(文本 + inline atom 元素)。
fn is_inline_node(node: &PmNode) -> bool {
    match node {
        PmNode::Text { .. } => true,
        PmNode::Element { name, .. } => matches!(name.as_str(), "image" | "html" | "hardbreak"),
    }
}

/// 连续 inline 子节点包进 paragraph,块级子节点原位保留。
fn wrap_inline_runs(children: Vec<PmNode>) -> Vec<PmNode> {
    let mut out: Vec<PmNode> = Vec::new();
    let mut run: Vec<PmNode> = Vec::new();
    for c in children {
        if is_inline_node(&c) {
            run.push(c);
        } else {
            if !run.is_empty() {
                out.push(PmNode::Element {
                    name: "paragraph".to_string(),
                    attrs: Vec::new(),
                    children: std::mem::take(&mut run),
                });
            }
            out.push(c);
        }
    }
    if !run.is_empty() {
        out.push(PmNode::Element {
            name: "paragraph".to_string(),
            attrs: Vec::new(),
            children: run,
        });
    }
    out
}

fn pop_mark(marks: &mut Vec<(String, Any)>, name: &str) {
    if let Some(pos) = marks.iter().rposition(|(n, _)| n == name) {
        marks.remove(pos);
    }
}

fn empty_obj() -> Any {
    Any::Map(Arc::new(HashMap::new()))
}

fn str_attr(key: &str, value: &str) -> (String, Any) {
    (key.to_string(), Any::String(Arc::from(value)))
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use yrs::types::text::Text as _;
    use yrs::{Doc, GetString as _, Transact};

    fn new_doc() -> (Doc, XmlFragmentRef) {
        let doc = Doc::new();
        let frag = doc.get_or_insert_xml_fragment(crate::modules::wiki::crdt::PM_ROOT);
        (doc, frag)
    }

    /// 全量初始化 + 按需增量同步;返回(顶层 tag 列表, 顶层子节点 BranchID 列表)。
    fn sync(doc: &Doc, frag: &XmlFragmentRef, before: &str, after: &str) -> SyncOutcome {
        let mut trx = doc.transact_mut();
        sync_pm_from_markdown(&mut trx, frag, before, after)
    }

    fn top_tags<T: ReadTxn>(trx: &T, frag: &XmlFragmentRef) -> Vec<String> {
        frag.children(trx)
            .map(|n| match n {
                XmlOut::Element(el) => el.tag().to_string(),
                _ => "<non-element>".to_string(),
            })
            .collect()
    }

    fn top_ids<T: ReadTxn>(trx: &T, frag: &XmlFragmentRef) -> Vec<yrs::BranchID> {
        frag.children(trx)
            .filter_map(|n| match n {
                XmlOut::Element(el) => Some(AsRef::<yrs::branch::Branch>::as_ref(&el).id()),
                _ => None,
            })
            .collect()
    }

    fn block_text<T: ReadTxn>(trx: &T, frag: &XmlFragmentRef, index: u32) -> String {
        match frag.get(trx, index) {
            Some(XmlOut::Element(el)) => el.get_string(trx),
            _ => String::new(),
        }
    }

    #[test]
    fn full_init_covers_schema() {
        let (doc, frag) = new_doc();
        let md = "# 标题\n\n正文 **加粗** *斜体* `代码` [链接](https://a.b \"题\") ~~删~~\n\n> 引用\n\n```rust\nfn main() {}\n```\n\n- 甲\n- 乙\n\n1. 一\n2. 二\n\n| 列A | 列B |\n| :- | -: |\n| 1 | 2 |\n\n---\n\n![图](/img.png \"说明\")\n";
        let out = sync(&doc, &frag, "", md);
        assert_eq!(out, SyncOutcome::Full);
        let trx = doc.transact();
        assert_eq!(
            top_tags(&trx, &frag),
            vec!["heading", "paragraph", "blockquote", "code_block", "bullet_list", "ordered_list", "table", "hr", "image-block"]
        );
        // heading attrs: level = 1
        let Some(XmlOut::Element(h)) = frag.get(&trx, 0) else { panic!() };
        assert_eq!(h.get_attribute(&trx, "level"), Some(yrs::Out::Any(Any::Number(1.0))));
        // image-block attrs: src / caption / ratio
        let Some(XmlOut::Element(img)) = frag.get(&trx, 8) else { panic!() };
        assert_eq!(img.get_attribute(&trx, "src"), Some(yrs::Out::Any(Any::String(Arc::from("/img.png")))));
        assert_eq!(img.get_attribute(&trx, "caption"), Some(yrs::Out::Any(Any::String(Arc::from("说明")))));
    }

    #[test]
    fn marks_become_delta_attributes() {
        let (doc, frag) = new_doc();
        sync(&doc, &frag, "", "a **b** `c` [d](https://x.y)");
        let trx = doc.transact();
        let Some(XmlOut::Element(p)) = frag.get(&trx, 0) else { panic!() };
        let runs: Vec<(String, Vec<String>)> = p
            .children(&trx)
            .filter_map(|n| match n {
                XmlOut::Text(t) => Some(t),
                _ => None,
            })
            .flat_map(|t| {
                t.diff(&trx, |_| ())
                    .into_iter()
                    .map(|d| {
                        let text = match d.insert {
                            yrs::Out::Any(Any::String(s)) => s.to_string(),
                            _ => String::new(),
                        };
                        let marks = d.attributes.map(|a| a.keys().map(|k| k.to_string()).collect()).unwrap_or_default();
                        (text, marks)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            runs,
            vec![
                ("a ".to_string(), vec![]),
                ("b".to_string(), vec!["strong".to_string()]),
                (" ".to_string(), vec![]),
                ("c".to_string(), vec!["inlineCode".to_string()]),
                (" ".to_string(), vec![]),
                ("d".to_string(), vec!["link".to_string()]),
            ]
        );
    }

    #[test]
    fn partial_replace_keeps_sibling_subtrees() {
        let (doc, frag) = new_doc();
        let before = "甲一\n\n乙二\n\n丙三";
        sync(&doc, &frag, "", before);
        let ids_before = top_ids(&doc.transact(), &frag);

        let after = "甲一\n\n乙二改\n\n丙三";
        let out = sync(&doc, &frag, before, after);
        assert_eq!(out, SyncOutcome::Partial);

        let trx = doc.transact();
        let ids_after = top_ids(&trx, &frag);
        assert_eq!(ids_after.len(), 3);
        // 首尾 block 子树原封不动(同一 Y item)
        assert_eq!(ids_after[0], ids_before[0]);
        assert_eq!(ids_after[2], ids_before[2]);
        // 中间被替换
        assert_ne!(ids_after[1], ids_before[1]);
        assert!(block_text(&trx, &frag, 1).contains("乙二改"));
    }

    #[test]
    fn partial_insert_block_in_middle() {
        let (doc, frag) = new_doc();
        let before = "甲\n\n丙";
        sync(&doc, &frag, "", before);
        let ids_before = top_ids(&doc.transact(), &frag);

        let after = "甲\n\n乙\n\n丙";
        let out = sync(&doc, &frag, before, after);
        assert_eq!(out, SyncOutcome::Partial);

        let trx = doc.transact();
        let ids_after = top_ids(&trx, &frag);
        assert_eq!(ids_after.len(), 3);
        assert_eq!(ids_after[0], ids_before[0]);
        assert_eq!(ids_after[2], ids_before[1]);
    }

    #[test]
    fn partial_delete_block() {
        let (doc, frag) = new_doc();
        let before = "甲\n\n乙\n\n丙";
        sync(&doc, &frag, "", before);
        let ids_before = top_ids(&doc.transact(), &frag);

        let after = "甲\n\n丙";
        let out = sync(&doc, &frag, before, after);
        assert_eq!(out, SyncOutcome::Partial);
        let trx = doc.transact();
        let ids_after = top_ids(&trx, &frag);
        assert_eq!(ids_after.len(), 2);
        assert_eq!(ids_after[0], ids_before[0]);
        assert_eq!(ids_after[1], ids_before[2]);
    }

    #[test]
    fn empty_after_clears_fragment() {
        let (doc, frag) = new_doc();
        sync(&doc, &frag, "", "甲");
        let out = sync(&doc, &frag, "甲", "");
        assert_eq!(out, SyncOutcome::Full);
        assert_eq!(frag.len(&doc.transact()), 0);
    }

    #[test]
    fn misalignment_falls_back_to_full_rebuild() {
        let (doc, frag) = new_doc();
        sync(&doc, &frag, "", "甲\n\n乙");
        // 人为塞进一个 markdown 无法产生的顶层节点,制造对不齐
        {
            let mut trx = doc.transact_mut();
            frag.insert(&mut trx, 0, XmlElementPrelim::empty("video"));
        }
        // 改动只触及第二个 block,未变前缀 "甲" 与 PM 子节点 video tag 失配 → 全量
        let out = sync(&doc, &frag, "甲\n\n乙", "甲\n\n乙改");
        assert_eq!(out, SyncOutcome::Full);
        let trx = doc.transact();
        assert_eq!(top_tags(&trx, &frag), vec!["paragraph", "paragraph"]);
        assert!(block_text(&trx, &frag, 1).contains("乙改"));
    }

    #[test]
    fn table_structure() {
        let (doc, frag) = new_doc();
        let md = "| h1 | h2 |\n| :- | -: |\n| a | b |\n";
        sync(&doc, &frag, "", md);
        let trx = doc.transact();
        let Some(XmlOut::Element(table)) = frag.get(&trx, 0) else { panic!() };
        let rows: Vec<String> = table
            .children(&trx)
            .map(|n| match n {
                XmlOut::Element(el) => el.tag().to_string(),
                _ => "?".to_string(),
            })
            .collect();
        assert_eq!(rows, vec!["table_header_row", "table_row"]);
        let Some(XmlOut::Element(head_row)) = table.get(&trx, 0) else { panic!() };
        let Some(XmlOut::Element(cell)) = head_row.get(&trx, 1) else { panic!() };
        assert_eq!(cell.tag().as_ref(), "table_header");
        assert_eq!(cell.get_attribute(&trx, "alignment"), Some(yrs::Out::Any(Any::String(Arc::from("right")))));
    }

    #[test]
    fn nested_list_and_inline_image_not_upgraded() {
        let (doc, frag) = new_doc();
        // 列表内独立图片段落保持 paragraph[image](不升格 image-block)
        let md = "- ![i](/x.png)\n  - 嵌套\n";
        sync(&doc, &frag, "", md);
        let trx = doc.transact();
        let Some(XmlOut::Element(list)) = frag.get(&trx, 0) else { panic!() };
        let Some(XmlOut::Element(item)) = list.get(&trx, 0) else { panic!() };
        let Some(XmlOut::Element(p)) = item.get(&trx, 0) else { panic!() };
        assert_eq!(p.tag().as_ref(), "paragraph");
        let Some(XmlOut::Element(img)) = p.get(&trx, 0) else { panic!() };
        assert_eq!(img.tag().as_ref(), "image");
    }
}
