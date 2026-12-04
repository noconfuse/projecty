//! wiki_edit_content 的 CRDT 通道: 连 collab WebSocket, 在 Y.Doc 的 MD_ROOT 上做**局部**文本替换。
//!
//! 为什么不能走 REST 整篇覆盖 (wiki_write_content): 有人在线协同编辑时,
//! 整篇替换会把别人的并发输入冲掉。这里改为把「old_string → new_string」的
//! 局部 diff 编码成 yrs update 发给服务端, 与在线人类的编辑走同一 CRDT 合并,
//! 互不丢失。服务端收到 agent 的 update 后在**同一 yrs 事务**内把 MD 镜像变更
//! 同步进 PM_ROOT 并合并广播 (见 backend/src/modules/wiki/collab.rs),
//! 在线人类实时可见。
//!
//! 帧协议 (裁剪版 y-protocols, 与 backend collab.rs / frontend collab.ts 一一对应):
//!   客户端 → 服务端: 首帧 Text JSON auth {"type":"auth","api_key":...,"client":"agent"};
//!                     之后 Binary [0,1,update...]
//!   服务端 → 客户端: [0,2,sv_len_be2,diff_len_be2,diff...]  SyncStep2 全量快照
//!                     [0,1,update...]                      CRDT update (含我们自己 edit 的 echo)
//!                     [1,...]                              awareness (忽略)
//!                     [5]{json} error / [6]{json} perm_changed / [7]{json} evicted

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, ReadTxn, Text as _, TextRef, Transact, TransactionMut, Update};

/// 与 backend crdt.rs 的 MD_ROOT 一致 (markdown 单向镜像根; PM_ROOT 由服务端同步, agent 不碰)。
const MD_ROOT: &str = "content";
/// 握手超时: 等服务端 SyncStep2 快照 + 初始权限帧
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// 回执超时: 等服务端把自己的编辑 echo 回来 (或任一 update 帧证明活性)
const ECHO_TIMEOUT: Duration = Duration::from_secs(5);

/// 局部编辑 Wiki 文档: 把正文中**唯一一处** old_string 替换为 new_string (CRDT 合并, 不覆盖并发编辑)。
pub async fn edit_wiki_content(
    base_url: &str,
    api_key: &str,
    wiki_id: &str,
    old_string: &str,
    new_string: &str,
) -> Result<Value> {
    if old_string.is_empty() {
        bail!("old_string 不能为空 (整篇替换请用 wiki_write_content)");
    }
    if old_string == new_string {
        bail!("old_string 与 new_string 相同, 没有要应用的修改");
    }

    // 1. 连 collab WebSocket + 首帧 auth (API Key + client:"agent" —— 服务端据此
    //    在同事务内同步 PM_ROOT 并把合并 update 广播给在线人类)
    let url = format!("{}/api/v1/wiki/collab?doc={wiki_id}", ws_base(base_url));
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .with_context(|| format!("connect {url}"))?;
    let auth = json!({"type":"auth","api_key":api_key,"client":"agent"});
    ws.send(Message::Text(auth.to_string().into())).await?;

    let doc = Doc::new();
    let md_text = doc.get_or_insert_text(MD_ROOT);

    // 2. 握手: 必须拿到全量快照 + 初始权限帧(write=true) 才能动手
    let handshake = async {
        let mut synced = false;
        let mut perm_ok = false;
        while let Some(msg) = ws.next().await {
            match handle_server_frame(&doc, msg.context("ws recv")?)? {
                FrameEvent::Snapshot => synced = true,
                FrameEvent::PermGranted => perm_ok = true,
                FrameEvent::PermDenied => bail!("当前账号对该文档没有写权限"),
                FrameEvent::Fatal(e) => bail!(e),
                FrameEvent::Update | FrameEvent::Other => {}
            }
            if synced && perm_ok {
                return Ok(());
            }
        }
        bail!("连接在握手完成前被关闭")
    };
    tokio::time::timeout(HELLO_TIMEOUT, handshake)
        .await
        .map_err(|_| anyhow!("握手超时: {}s 内没收齐快照+权限帧", HELLO_TIMEOUT.as_secs()))??;

    // 3. 唯一性校验 + 局部替换 (唯一性语义仿 agentd edit_file)
    let before = {
        let trx = doc.transact();
        md_text.get_string(&trx)
    };
    let hits = before.match_indices(old_string).count();
    if hits == 0 {
        bail!(
            "old_string 在文档中找不到 (可能刚被他人改掉)。请先 wiki_read_content 读最新内容再试。"
        );
    }
    if hits > 1 {
        bail!(
            "old_string 在文档中出现 {hits} 处, 不唯一。请扩大上下文 (多带几行前后内容) 让它只命中一处。"
        );
    }
    let after = before.replacen(old_string, new_string, 1);

    // 4. 同事务: 取 sv → 应用文本 diff → 编码出「只有这次编辑」的 update
    let update = {
        let mut trx = doc.transact_mut();
        let sv = trx.state_vector();
        apply_text_diff(&mut trx, &md_text, &before, &after);
        trx.encode_state_as_update_v1(&sv)
    };
    let mut frame = Vec::with_capacity(2 + update.len());
    frame.push(0);
    frame.push(1);
    frame.extend_from_slice(&update);
    ws.send(Message::Binary(frame.into())).await?;

    // 5. 等回执: 服务端广播合并 update 时**不跳过** agent (PM 同步是服务端产生的,
    //    我们本地没有), 所以自己的编辑一定会 echo 回来。任一 [0,1] 帧都算活性确认;
    //    中途降级/出错/断连则结果未知, 让 agent 重读核对 (宁可报错也不谎报成功)。
    let wait_echo = async {
        while let Some(msg) = ws.next().await {
            match handle_server_frame(&doc, msg.context("ws recv")?)? {
                FrameEvent::Update => return Ok(()),
                FrameEvent::PermDenied => {
                    bail!("编辑期间被降级为只读, 编辑结果未知 —— 请 wiki_read_content 核对")
                }
                FrameEvent::Fatal(e) => bail!("{e}; 编辑结果未知 —— 请 wiki_read_content 核对"),
                FrameEvent::Snapshot | FrameEvent::PermGranted | FrameEvent::Other => {}
            }
        }
        bail!("连接在收到回执前被关闭, 编辑结果未知 —— 请 wiki_read_content 核对")
    };
    tokio::time::timeout(ECHO_TIMEOUT, wait_echo)
        .await
        .map_err(|_| anyhow!("等待服务端回执超时, 编辑结果未知 —— 请 wiki_read_content 核对"))??;

    let _ = ws.close(None).await;
    Ok(json!({ "edited": true, "wiki_id": wiki_id }))
}

enum FrameEvent {
    /// [0,2] SyncStep2 全量快照已应用
    Snapshot,
    /// [0,1] update 已应用
    Update,
    /// [6] 初始权限帧: 有写权限
    PermGranted,
    /// [6] 任意时机 write=false (初始只读 或 中途降级)
    PermDenied,
    /// awareness / 无关帧
    Other,
    /// [5] error / [7] evicted / 连接关闭
    Fatal(String),
}

fn handle_server_frame(doc: &Doc, msg: Message) -> Result<FrameEvent> {
    let data = match msg {
        Message::Binary(b) => b,
        Message::Close(_) => return Ok(FrameEvent::Fatal("服务端关闭了连接".into())),
        _ => return Ok(FrameEvent::Other), // ping/pong 等
    };
    if data.is_empty() {
        return Ok(FrameEvent::Other);
    }
    match data[0] {
        0 if data.len() >= 2 && data[1] == 1 => {
            // Update: [0,1,update...]
            let u = Update::decode_v1(&data[2..]).map_err(|e| anyhow!("update decode: {e:?}"))?;
            doc.transact_mut()
                .apply_update(u)
                .map_err(|e| anyhow!("update apply: {e}"))?;
            Ok(FrameEvent::Update)
        }
        0 if data.len() >= 6 && data[1] == 2 => {
            // SyncStep2: [0,2,sv_len_be2,diff_len_be2,diff...] (服务端恒写 sv_len=0)
            let sv_len = u16::from_be_bytes([data[2], data[3]]) as usize;
            let diff_len = u16::from_be_bytes([data[4], data[5]]) as usize;
            let start = 6 + sv_len;
            let end = (start + diff_len).min(data.len());
            let u = Update::decode_v1(&data[start..end])
                .map_err(|e| anyhow!("snapshot decode: {e:?}"))?;
            doc.transact_mut()
                .apply_update(u)
                .map_err(|e| anyhow!("snapshot apply: {e}"))?;
            Ok(FrameEvent::Snapshot)
        }
        5 => {
            let v: Value = serde_json::from_slice(&data[1..]).unwrap_or(Value::Null);
            let msg = v
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("未知错误");
            Ok(FrameEvent::Fatal(format!("服务端错误: {msg}")))
        }
        6 => {
            let v: Value = serde_json::from_slice(&data[1..]).unwrap_or(Value::Null);
            let write = v.get("write").and_then(|w| w.as_bool()).unwrap_or(false);
            let initial = v.get("initial").and_then(|w| w.as_bool()).unwrap_or(false);
            if !write {
                Ok(FrameEvent::PermDenied)
            } else if initial {
                Ok(FrameEvent::PermGranted)
            } else {
                Ok(FrameEvent::Other) // 中途恢复可写, 不关心
            }
        }
        7 => Ok(FrameEvent::Fatal("被服务端移出协作 (权限变更)".into())),
        _ => Ok(FrameEvent::Other), // [1] awareness 等
    }
}

/// 把 before → after 的最小改动应用到 MD 文本 (公共前后缀 diff)。
/// diff 按 char 对齐 (保证不切 UTF-8 字符); 但 yrs Doc 默认 offset_kind=Bytes,
/// insert/remove_range 的索引与长度按 **UTF-8 字节** 计 (split_str 对 Bytes 直接
/// str.split_at, 非字符边界会 panic), 所以传入前要把 char 偏移换算成字节偏移。
/// (update 编码层 Item.len 恒按 UTF-16, 与 yjs/服务端兼容, 与本地 offset_kind 无关)
fn apply_text_diff(trx: &mut TransactionMut, text: &TextRef, before: &str, after: &str) {
    let b: Vec<char> = before.chars().collect();
    let a: Vec<char> = after.chars().collect();
    let mut p = 0;
    while p < b.len() && p < a.len() && b[p] == a[p] {
        p += 1;
    }
    let mut q = 0;
    while q < b.len() - p && q < a.len() - p && b[b.len() - 1 - q] == a[a.len() - 1 - q] {
        q += 1;
    }
    // char 偏移 → 字节偏移
    let byte_p: usize = b[..p].iter().map(|c| c.len_utf8()).sum();
    let removed_bytes: usize = b[p..b.len() - q].iter().map(|c| c.len_utf8()).sum();
    if removed_bytes > 0 {
        text.remove_range(trx, byte_p as u32, removed_bytes as u32);
    }
    if a.len() > p + q {
        let mid: String = a[p..a.len() - q].iter().collect();
        text.insert(trx, byte_p as u32, &mid);
    }
}

/// http(s)://host → ws(s)://host
fn ws_base(base_url: &str) -> String {
    let s = base_url.trim_end_matches('/');
    if let Some(rest) = s.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = s.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        s.to_owned()
    }
}
