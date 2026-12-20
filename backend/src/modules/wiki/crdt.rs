//! CRDT 真源 ↔ AST 派生视图。
//! wikis.content_ast 是单向派生视图,本模块提供 Yrs Doc 初始化、真源编码解码、AST 渲染。

use serde_json::Value;
use yrs::Xml as _;
use yrs::types::map::Map as _;
use yrs::types::xml::XmlFragment as _;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{Any, Out, StateVector};
use yrs::{Doc, GetString, ReadTxn, Text as _, Transact};

use super::ast::parse_markdown;

pub const MD_ROOT: &str = "content";
/// ProseMirror 文档在 Y.Doc 里的根（与前端 ySync 约定一致）。
pub const PM_ROOT: &str = "prosemirror";
/// 音/视频播放器宽度表（与前端 WikiEditor 的 MEDIA_WIDTH_ROOT 一致）。
pub const MEDIA_WIDTH_ROOT: &str = "wiki-media-width";

pub fn init_markdown_doc(source: &str) -> Doc {
    let doc = Doc::new();
    let text = doc.get_or_insert_text(MD_ROOT);
    let mut trx = doc.transact_mut();
    text.insert(&mut trx, 0, source);
    drop(trx);
    doc
}

pub fn encode_state(doc: &Doc) -> (Vec<u8>, Vec<u8>) {
    let trx = doc.transact();
    encode_state_in(&trx)
}

pub fn decode_state(bytes: &[u8]) -> Result<Doc, String> {
    let update = yrs::Update::decode_v1(bytes).map_err(|e| format!("真源解码失败: {e:?}"))?;
    let doc = Doc::new();
    {
        let mut trx = doc.transact_mut();
        trx.apply_update(update).map_err(|e| format!("真源恢复失败: {e:?}"))?;
    }
    Ok(doc)
}

pub fn markdown_source(doc: &Doc) -> String {
    let trx = doc.transact();
    markdown_source_in(&trx)
}

/// 同上，但复用调用方**已经持有**的事务。
/// 协作路径要它：逐行作者必须在**同一把写锁内**取 before/after 文本
/// （外面再 `doc.transact()` 会和已持有的写锁互等），见 `blame.rs` 的模块注释。
pub fn markdown_source_in<T: ReadTxn>(trx: &T) -> String {
    trx.get_text(MD_ROOT).map(|t| t.get_string(trx)).unwrap_or_default()
}

/// 同上，但复用调用方已经持有的事务；返回原始状态与状态向量。
pub fn encode_state_in<T: ReadTxn>(trx: &T) -> (Vec<u8>, Vec<u8>) {
    let sv_bin = trx.state_vector().encode_v1();
    let state = trx.encode_state_as_update_v1(&StateVector::default());
    (state, sv_bin)
}

pub fn render_markdown_ast(doc: &Doc) -> Value {
    let source = markdown_source(doc);
    parse_markdown(&source)
}

/// 正文里媒体的展示尺寸 —— 图片缩放比例与音/视频像素宽度。
///
/// 这些数据**只在 Y.Doc 里，不进 markdown**（图片 ratio 是 image-block 节点的属性，
/// 音/视频宽度在 `wiki-media-width` Y.Map 里，markdown 镜像序列化时两者都被丢弃）。
/// 公开页只拿得到 markdown，要还原编辑器里「用户拖出来的大小」，只能从这里捞。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct MediaStyles {
    /// 图片 src → 缩放比例（image-block 的 ratio；语义：显示宽 = 正文列宽 × ratio）
    pub image_ratios: std::collections::HashMap<String, f64>,
    /// 音/视频 URL → 像素宽度（用户拖拽把手的定宽）
    pub media_widths: std::collections::HashMap<String, f64>,
}

pub fn extract_media_styles(doc: &Doc) -> MediaStyles {
    let trx = doc.transact();
    let mut styles = MediaStyles::default();
    // 图片：遍历 ProseMirror XmlFragment，找 image-block 节点的 src/ratio 属性
    if let Some(fragment) = trx.get_xml_fragment(PM_ROOT) {
        for node in fragment.successors(&trx) {
            let yrs::types::xml::XmlOut::Element(el) = node else { continue };
            if el.tag().as_ref() != "image-block" {
                continue;
            }
            let mut src = None;
            let mut ratio = None;
            for (key, value) in el.attributes(&trx) {
                match (key, value) {
                    ("src", Out::Any(Any::String(s))) => src = Some(s.to_string()),
                    ("ratio", Out::Any(Any::Number(n))) => ratio = Some(n),
                    _ => {}
                }
            }
            if let (Some(src), Some(ratio)) = (src, ratio) {
                styles.image_ratios.insert(src, ratio);
            }
        }
    }
    // 音/视频：wiki-media-width Y.Map（URL → px 宽度）
    if let Some(map) = trx.get_map(MEDIA_WIDTH_ROOT) {
        for (key, value) in map.iter(&trx) {
            if let Out::Any(Any::Number(n)) = value {
                styles.media_widths.insert(key.to_string(), n);
            }
        }
    }
    styles
}
