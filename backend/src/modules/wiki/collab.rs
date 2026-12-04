//! Wiki 实时协作:CollabSession Actor + DashMap Registry + y-protocols 二进制帧 WebSocket。
//! 客户端通过 GET /api/v1/wiki/collab?doc={uuid} 升级 WebSocket;
//! 首帧 JSON {"type":"auth","token":"..."} 认证(10s 超时),之后所有帧走 y-protocols 二进制协议。
//! auth 帧可带可选 `client:"agent"`：标识 AI agent 连接——其 update 只写 MD_ROOT 镜像，
//! 服务端在同一 yrs 事务内把镜像变更同步进 PM_ROOT（`md_to_pm` 模块），合并成单个 update 广播。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{
    Query, State,
    ws::{Message, WebSocket, WebSocketUpgrade},
};
use axum::response::IntoResponse;
use chrono::Utc;
use dashmap::DashMap;
use jsonwebtoken::{DecodingKey, Validation, decode as jwt_decode};
use projecty_entity::users as users_ent;
use projecty_entity::wiki_crdt as wiki_crdt_ent;
use projecty_entity::wikis as wikis_ent;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tracing::{error, info, warn};
use uuid::Uuid;
use yrs::updates::decoder::Decode;
use yrs::{Doc, ReadTxn, Transact};

use crate::modules::wiki::blame;
use crate::modules::wiki::crdt::{PM_ROOT, decode_state, encode_state_in, markdown_source, markdown_source_in};
use crate::modules::wiki::md_to_pm;
use crate::modules::wiki::service::{self, WikiPerm};
use crate::state::AppState;

// ---------- 全局 Registry ----------

/// actor_id → (user_id, PeerMsg sender)
type PeerMap = HashMap<usize, (Uuid, mpsc::Sender<PeerMsg>)>;

/// 单个文档的会话条目：协作文档 + 互斥的 peer 表 + 逐行作者状态。
#[derive(Clone)]
pub struct DocEntry {
    pub doc: Doc,
    pub peers: Arc<AsyncMutex<PeerMap>>,
    /// **逐行作者**，与 `doc` 的 `content` 镜像**逐行对齐**（见 `blame.rs`）。
    ///
    /// ⚠️ 用 `std::sync::Mutex` 而不是 tokio 的：它必须在**持有 yrs 写锁的那一小段里**
    /// 更新（否则 before/after 之间会插进别人的编辑，归属就串了），
    /// 而 `yrs::TransactionMut` 是 `!Send` —— 跨 `.await` 持有它会让整个 future
    /// 不再是 `Send`，`on_upgrade` 直接编译不过。这里临界区只有微秒级，不会卡 worker。
    pub blame: Arc<Mutex<blame::Tracker>>,
    /// 本协作会话**创建那一刻**的 `wikis.version`。会话收尾时用它判断「这一场到底有没有真改过」
    /// —— 只是打开看看也会连上协作 WS，不能凭「连过」就发变更通知。
    pub start_version: i32,
}

pub struct SessionRegistry {
    pub docs: DashMap<Uuid, DocEntry>,
    pub next_actor: AtomicUsize,
}

/// 取锁时**不理会中毒**：跟踪器是个纯缓存，里面的数据坏了最多是「标不出来」，
/// 不该让一篇文档的协作连接因为别处 panic 过一次就永久连不上。
/// pub(crate)：批注通知（`annotations.rs`）也要读在线会话的 Tracker 快照。
pub(crate) fn lock_blame(m: &Mutex<blame::Tracker>) -> std::sync::MutexGuard<'_, blame::Tracker> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl SessionRegistry {
    pub fn new() -> Self {
        Self {
            docs: DashMap::new(),
            next_actor: AtomicUsize::new(1),
        }
    }

    pub async fn get_or_create(&self, doc_id: Uuid, db: &sea_orm::DatabaseConnection) -> Result<DocEntry, String> {
        if let Some(rec) = self.docs.get(&doc_id) {
            return Ok(rec.value().clone());
        }
        let row = wiki_crdt_ent::Entity::find()
            .filter(wiki_crdt_ent::Column::WikiId.eq(doc_id))
            .one(db)
            .await
            .map_err(|e| format!("DB 错误: {e}"))?
            .ok_or_else(|| "文档不存在".to_string())?;
        let doc = decode_state(&row.crdt_state)?;
        // 逐行作者：从库里那份恢复，并用**当前文本**校验指纹 —— 对不上就整份降级成
        // 「未标注」，绝不拿着旧标注去对新的行（错标比不标糟得多）。
        let blame = blame::Tracker::from_stored(row.line_authors.as_ref(), &markdown_source(&doc));
        let start_version = wikis_ent::Entity::find_by_id(doc_id)
            .one(db)
            .await
            .map_err(|e| format!("DB 错误: {e}"))?
            .map(|w| w.version)
            .unwrap_or(0);
        let entry = DocEntry {
            doc,
            peers: Arc::new(AsyncMutex::new(HashMap::new())),
            blame: Arc::new(Mutex::new(blame)),
            start_version,
        };
        self.docs.insert(doc_id, entry.clone());
        Ok(entry)
    }

    pub fn remove_if_empty(&self, doc_id: &Uuid) {
        if let Some(rec) = self.docs.get(doc_id) {
            let peers = rec.value().peers.clone();
            if peers.try_lock().is_ok_and(|p| p.is_empty()) {
                drop(rec);
                self.docs.remove(doc_id);
            }
        }
    }

    /// 成员/角色变更后主动重校验该项目下所有在线协作会话的权限。
    /// 权限降级为只读 → 推 PermChanged(false); 权限收回 → 推 Evicted。
    pub async fn recheck_team(&self, db: &sea_orm::DatabaseConnection, project_id: Uuid) {
        let wikis = match wikis_ent::Entity::find()
            .filter(wikis_ent::Column::Scope.eq("project"))
            .filter(wikis_ent::Column::ScopeId.eq(project_id))
            .filter(wikis_ent::Column::DeletedAt.is_null())
            .all(db)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                error!(?e, "recheck_team db err");
                return;
            }
        };
        let mut touched = 0usize;
        for wiki in wikis {
            touched += self.recheck_wiki_peers(db, &wiki).await;
        }
        info!(%project_id, touched, "recheck_team done");
    }

    /// 文档级授权变更后(全局知识库),重校验该文档所有在线 peer。
    pub async fn recheck_doc(&self, db: &sea_orm::DatabaseConnection, wiki_id: Uuid) {
        let wiki = match wikis_ent::Entity::find_by_id(wiki_id).filter(wikis_ent::Column::DeletedAt.is_null()).one(db).await {
            Ok(Some(w)) => w,
            Ok(None) => return,
            Err(e) => {
                error!(?e, "recheck_doc db err");
                return;
            }
        };
        let touched = self.recheck_wiki_peers(db, &wiki).await;
        if touched > 0 {
            info!(%wiki_id, touched, "recheck_doc done");
        }
    }

    /// 目录级授权变更后,重校验**该目录下所有在线协作会话**。
    ///
    /// 为什么不能只重校验「目录」本身:目录授权是**被里面的文档继承**的,生效对象是
    /// 文档而不是目录 —— 漏掉这一步的表现是「授权改了,但正在协作的人仍按旧权限写着」,
    /// 直到他自己刷新或重连。
    pub async fn recheck_folder(&self, db: &sea_orm::DatabaseConnection, folder_id: Uuid) {
        let docs = match wikis_ent::Entity::find()
            .filter(wikis_ent::Column::FolderId.eq(folder_id))
            .filter(wikis_ent::Column::DeletedAt.is_null())
            .all(db)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                error!(?e, "recheck_folder db err");
                return;
            }
        };
        let mut touched = 0usize;
        for wiki in docs {
            touched += self.recheck_wiki_peers(db, &wiki).await;
        }
        info!(%folder_id, touched, "recheck_folder done");
    }

    /// 重校验单篇文档的在线 peer 权限,返回触达的 peer 数。
    async fn recheck_wiki_peers(&self, db: &sea_orm::DatabaseConnection, wiki: &wikis_ent::Model) -> usize {
        let Some(rec) = self.docs.get(&wiki.id) else {
            return 0;
        };
        let peers = rec.value().peers.clone();
        drop(rec);
        let mut snapshot = HashMap::new();
        {
            let p = peers.lock().await;
            for (actor, (uid, tx)) in p.iter() {
                snapshot.insert(*actor, (*uid, tx.clone()));
            }
        }
        let mut touched = 0usize;
        // 超管集合(批量一次查):与 HTTP/WS 握手侧的超管旁路一致,授权变更不降级不踢出。
        // ⚠️ 内置文档(产品使用手册)例外 —— 它对任何人不可写,超管也不能借这条捷径
        //    把只读态翻回可写,所以让它落到下面的 check_permission(Write) 去拿 false。
        let builtin_readonly = service::is_builtin_readonly(wiki);
        let uids: Vec<Uuid> = snapshot.values().map(|(uid, _)| *uid).collect();
        let super_ids: std::collections::HashSet<Uuid> = if uids.is_empty() {
            std::collections::HashSet::new()
        } else {
            users_ent::Entity::find()
                .filter(users_ent::Column::Id.is_in(uids))
                .filter(users_ent::Column::SystemRole.eq("super_admin"))
                .all(db)
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|u| u.id)
                .collect()
        };
        for (actor, (uid, tx)) in snapshot {
            touched += 1;
            if super_ids.contains(&uid) && !builtin_readonly {
                let _ = tx.send(PeerMsg::PermChanged { write: true }).await;
                continue;
            }
            let ok_read = service::check_permission(db, uid, wiki, WikiPerm::Read).await.unwrap_or(false);
            let ok_write = service::check_permission(db, uid, wiki, WikiPerm::Write).await.unwrap_or(false);
            if !ok_read {
                let _ = tx.send(PeerMsg::Evicted).await;
                info!(%wiki.id, actor, %uid, "recheck: evicted");
            } else if !ok_write {
                let _ = tx.send(PeerMsg::PermChanged { write: false }).await;
                info!(%wiki.id, actor, %uid, "recheck: perm_changed read_only");
            } else {
                let _ = tx.send(PeerMsg::PermChanged { write: true }).await;
            }
        }
        touched
    }
}

// ---------- Actor loop ----------

#[derive(Debug)]
pub(crate) enum PeerMsg {
    Binary(Vec<u8>),
    PermChanged { write: bool },
    Evicted,
}

struct Session {
    doc_id: Uuid,
    actor_id: usize,
    user_id: Uuid,
    /// 超管:跳过周期权限复查(握手时已全权放行)
    is_super: bool,
    peer_rx: mpsc::Receiver<PeerMsg>,
    peers: Arc<AsyncMutex<PeerMap>>,
    db: sea_orm::DatabaseConnection,
    dirty: bool,
    update_count: i64,
    read_only: Arc<AtomicBool>,
    /// 本文档的逐行作者状态（与 `DocEntry::blame` 是同一份）
    blame: Arc<Mutex<blame::Tracker>>,
    /// agent 身份（auth 帧 `client:"agent"`）：其 update 只写 MD_ROOT 镜像，
    /// 需要在**同一 yrs 事务**内把镜像变更同步进 PM_ROOT（`md_to_pm`），
    /// 并把「agent update + PM 同步」合并成单个 update 广播，否则在线人类看不到。
    is_agent: bool,
}

// ---------- HTTP upgrade ----------

#[derive(Debug, Deserialize)]
pub struct CollabQuery {
    pub doc: Uuid,
}

pub async fn ws_handler(State(state): State<AppState>, Query(q): Query<CollabQuery>, ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(move |socket| async move { handle_socket(state, q.doc, socket).await })
}

async fn handle_socket(state: AppState, doc_id: Uuid, mut socket: WebSocket) {
    // 10s auth 超时
    let auth_result = match tokio::time::timeout(Duration::from_secs(10), socket.recv()).await {
        Ok(Some(Ok(Message::Text(text)))) => resolve_auth(&text, &state).await,
        Ok(Some(Ok(_))) => Err("首帧必须是 JSON auth".into()),
        Ok(Some(Err(_))) | Ok(None) => Err("连接已关闭".into()),
        Err(_) => Err("auth 超时".into()),
    };
    let (user_id, is_super, is_agent) = match auth_result {
        Ok(v) => v,
        Err(msg) => {
            let _ = socket.send(Message::Binary(Bytes::from(build_error_msg(&msg)))).await;
            return;
        }
    };

    // 权限校验
    let wiki = match wikis_ent::Entity::find().filter(wikis_ent::Column::Id.eq(doc_id)).one(&state.db).await {
        Ok(Some(w)) => w,
        Ok(None) => {
            let _ = socket.send(Message::Binary(Bytes::from(build_error_msg("文档不存在")))).await;
            return;
        }
        Err(e) => {
            error!(?e, "wiki lookup");
            return;
        }
    };
    let ok = is_super
        || match service::check_permission(&state.db, user_id, &wiki, WikiPerm::Read).await {
            Ok(v) => v,
            Err(e) => {
                error!(?e, "permission check");
                return;
            }
        };
    if !ok {
        let _ = socket.send(Message::Binary(Bytes::from(build_error_msg("无访问权限")))).await;
        return;
    }
    // 握手时确定初始写权限:只读用户连接即进入只读态(此前等 60s 兜底,期间 update 可污染真源)
    // ⚠️ 内置文档(产品使用手册)对任何人不可写,所以这里的 `is_super ||` 捷径要**先被内置判据挡掉**
    //    —— 否则超管连上手册就是可写态。理由见 `service::is_builtin_readonly`。
    let ok_write = !service::is_builtin_readonly(&wiki) && (is_super || service::check_permission(&state.db, user_id, &wiki, WikiPerm::Write).await.unwrap_or(false));

    // 加载真源(doc_id=wiki_id)
    let entry = match state.wiki_registry.get_or_create(doc_id, &state.db).await {
        Ok(p) => p,
        Err(e) => {
            let _ = socket.send(Message::Binary(Bytes::from(build_error_msg(&e)))).await;
            return;
        }
    };
    let peers = entry.peers.clone();
    let doc = Arc::new(entry.doc.clone());
    // PM_ROOT 引用提前取好：agent 会话每次 update 都要在同一事务里同步它。
    // 根在事务外创建过一次后终生稳定，这里只是廉价查找。
    let pm_frag = doc.get_or_insert_xml_fragment(PM_ROOT);

    // 注册 peer
    let actor = state.wiki_registry.next_actor.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel::<PeerMsg>(64);
    {
        let mut p = peers.lock().await;
        for (_, (_, peer_tx)) in p.iter() {
            let _ = peer_tx.try_send(PeerMsg::Binary(vec![1]));
        }
        p.insert(actor, (user_id, tx));
        info!(%doc_id, actor, is_agent, "peer joined");
    }

    // 先给新 peer 发 SyncStep2(完整 state snapshot)
    {
        let trx = doc.transact();
        let diff = trx.encode_state_as_update_v1(&yrs::StateVector::default());
        let sync = build_sync_step2(&diff);
        let _ = socket.send(Message::Binary(Bytes::from(sync))).await;
    }
    // 下发初始权限帧(initial=true,前端静默置态不弹提示)
    let _ = socket.send(Message::Binary(Bytes::from(build_perm_frame(ok_write, true)))).await;

    let read_only = Arc::new(AtomicBool::new(!ok_write));
    let mut session = Session {
        doc_id,
        actor_id: actor,
        user_id,
        is_super,
        peer_rx: rx,
        peers: peers.clone(),
        db: state.db.clone(),
        dirty: false,
        update_count: 0,
        read_only: read_only.clone(),
        blame: entry.blame.clone(),
        is_agent,
    };
    let mut last_flush = tokio::time::Instant::now();
    let mut tick_counter: u32 = 0;

    loop {
        tokio::select! {
            msg = socket.recv() => match msg {
                Some(Ok(Message::Binary(data))) => {
                    // awareness 帧 [1, ...]: 无状态纯转发给其他 peers
                    if !data.is_empty() && data[0] == 1 {
                        let frame = data.to_vec();
                        let peers_snap = session.peers.lock().await;
                        for (peer_actor, (_, peer_tx)) in peers_snap.iter() {
                            if *peer_actor == session.actor_id { continue; }
                            let _ = peer_tx.try_send(PeerMsg::Binary(frame.clone()));
                        }
                        drop(peers_snap);
                        continue;
                    }
                    if let Some(update_bytes) = extract_update(&data) {
                        // 只读态: 拦截所有本地 update,防止降级后继续污染真源
                        if session.read_only.load(Ordering::Acquire) { continue; }
                        let u = match yrs::Update::decode_v1(&update_bytes) {
                            Ok(u) => u,
                            Err(e) => { warn!(?e, "update decode fail"); continue; }
                        };
                        // 逐行作者：在**同一把 yrs 写锁内**取 before/after 文本 —— 这段差异
                        // 就是**这一个 update** 造成的，归属不会串到别人的编辑上。
                        // 这是「哪一行是谁写的」唯一能算准的时机：事后从纯文本快照里算不出来
                        // （详见 blame.rs 的模块注释）。
                        // ⚠️ 这个块里**不能出现 `.await`**：`TransactionMut` 是 `!Send`，
                        //    跨 await 持有会让整个 future 不再是 `Send`、`on_upgrade` 编译不过。
                        // agent 追加：同一事务内把 MD 镜像变更同步进 PM_ROOT（否则在线人类
                        // 看不到 agent 的编辑），并把「agent update + PM 同步」合并成单个
                        // update 广播 —— 只转发原始 update 的话 PM 变更就丢在服务端了。
                        let merged = {
                            let mut trx = doc.transact_mut();
                            let sv_before = session.is_agent.then(|| trx.state_vector());
                            let before = markdown_source_in(&trx);
                            let _ = trx.apply_update(u);
                            let after = markdown_source_in(&trx);
                            if before != after {
                                lock_blame(&session.blame).apply(&before, &after, user_id, Utc::now().timestamp());
                                if session.is_agent {
                                    let outcome = md_to_pm::sync_pm_from_markdown(&mut trx, &pm_frag, &before, &after);
                                    if outcome != md_to_pm::SyncOutcome::Noop {
                                        info!(%doc_id, actor = session.actor_id, ?outcome, "md_to_pm synced");
                                    }
                                }
                            }
                            sv_before.map(|sv| trx.encode_state_as_update_v1(&sv))
                        };
                        let outgoing = merged.as_deref().unwrap_or(&update_bytes);
                        let mut frame = Vec::with_capacity(2 + outgoing.len());
                        frame.push(0);
                        frame.push(1);
                        frame.extend_from_slice(outgoing);
                        let peers_snap = session.peers.lock().await;
                        for (peer_actor, (_, peer_tx)) in peers_snap.iter() {
                            // agent 自己也收一份：PM 同步是服务端产生的，agent 本地 doc 没有
                            // （重复 apply 幂等；人类 peer 仍跳过自己 —— 原始 update 它本地已有）
                            if *peer_actor == session.actor_id && !session.is_agent { continue; }
                            let _ = peer_tx.send(PeerMsg::Binary(frame.clone())).await;
                        }
                        drop(peers_snap);
                        session.dirty = true;
                        session.update_count += 1;

                        if session.update_count >= 50 || tokio::time::Instant::now() - last_flush > Duration::from_secs(5) {
                            if let Err(e) = flush(&session, &doc, doc_id, user_id).await { error!(%e, "persist fail"); }
                            session.dirty = false; session.update_count = 0;
                            last_flush = tokio::time::Instant::now();
                        }
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => { error!(?e, "socket recv"); break; }
                None => break,
            },
            msg = session.peer_rx.recv() => match msg {
                Some(PeerMsg::Binary(data)) => { let _ = socket.send(Message::Binary(Bytes::from(data))).await; }
                Some(PeerMsg::PermChanged { write }) => {
                    session.read_only.store(!write, Ordering::Release);
                    let _ = socket.send(Message::Binary(Bytes::from(build_perm_frame(write, false)))).await;
                }
                Some(PeerMsg::Evicted) => {
                    let _ = socket.send(Message::Binary(Bytes::from(build_evict_frame()))).await;
                    break;
                }
                None => break,
            },
            _ = tokio::time::sleep(Duration::from_secs(5)) => {
                if session.dirty {
                    if let Err(e) = flush(&session, &doc, doc_id, user_id).await { error!(%e, "flush fail"); }
                    session.dirty = false; session.update_count = 0;
                    last_flush = tokio::time::Instant::now();
                }
                // 60s 兜底重校验权限 (12 × 5s);超管握手时已全权放行,跳过
                tick_counter += 1;
                if tick_counter.is_multiple_of(12) && !session.is_super {
                    let wiki = wikis_ent::Entity::find().filter(wikis_ent::Column::Id.eq(session.doc_id)).one(&session.db).await.ok().flatten();
                    if let Some(w) = wiki {
                        let ok_read = service::check_permission(&session.db, session.user_id, &w, WikiPerm::Read).await.unwrap_or(false);
                        let ok_write = service::check_permission(&session.db, session.user_id, &w, WikiPerm::Write).await.unwrap_or(false);
                        if !ok_read {
                            let _ = socket.send(Message::Binary(Bytes::from(build_perm_frame(false, false)))).await;
                            let _ = socket.send(Message::Binary(Bytes::from(build_evict_frame()))).await;
                            break;
                        } else if !ok_write && !session.read_only.load(Ordering::Acquire) {
                            session.read_only.store(true, Ordering::Release);
                            let _ = socket.send(Message::Binary(Bytes::from(build_perm_frame(false, false)))).await;
                        } else if ok_write && session.read_only.load(Ordering::Acquire) {
                            session.read_only.store(false, Ordering::Release);
                            let _ = socket.send(Message::Binary(Bytes::from(build_perm_frame(true, false)))).await;
                        }
                    }
                }
            }
        }
    }

    // 退出
    {
        let mut p = peers.lock().await;
        p.remove(&actor);
        let is_empty = p.is_empty();
        drop(p);
        info!(%doc_id, actor, "peer left");
        // 本会话有未落库编辑，退出前先落库 —— 不能等「最后一个 peer 离开」：
        // agent 短连接编辑完即走，若还有别的 peer 在线，is_empty=false，
        // 编辑将只留在内存里，直到他人触发编辑或服务重启（丢失）。
        if session.dirty {
            let _ = flush(&session, &doc, doc_id, user_id).await;
            session.dirty = false;
        }
        if is_empty {
            // 变更通知（docs/15 §7 的**协作路径覆盖**）：collab 的 5s 周期落库不写 operation_logs
            // （§4.2 的噪音控制），于是人工在浏览器里编辑**永远不会**走到 REST 保存那条通知路径。
            // 这里在「最后一个编辑者离开」时补一次 —— 一次编辑会话一条。
            // ⚠️ 先确认版本比会话开始时前进过：只打开看看也会连上协作 WS，不能凭「连过」就发。
            // ⚠️ actor 取**最后离开的人**：`Session` 里没记「最后编辑者」，单编辑者场景恒正确，
            //    多人同时编辑时通知文案里的「谁改的」可能记成最后离开的那位。
            let changed = wikis_ent::Entity::find_by_id(doc_id)
                .one(&session.db)
                .await
                .ok()
                .flatten()
                .is_some_and(|w| w.version > entry.start_version);
            if changed && let Err(e) = service::notify_doc_session_end(&session.db, doc_id, user_id).await {
                error!(%e, "doc-change notify fail");
            }
            state.wiki_registry.remove_if_empty(&doc_id);
        }
    }
}

async fn flush(session: &Session, doc: &Doc, wiki_id: Uuid, actor_id: Uuid) -> Result<(), String> {
    // 逐行作者必须与 `crdt_state` 取自**同一时刻**：先拿 yrs 读锁（它会挡住所有 update），
    // 再读跟踪器。加锁顺序与 update 分支一致（都是「先 doc 锁、后 blame 锁」），不会死锁。
    // ⚠️ 这个块里不能有 `.await`（`Transaction` 也是 `!Send`）。
    let (crdt_state, state_vector, text, line_authors) = {
        let trx = doc.transact();
        let text = markdown_source_in(&trx);
        let line_authors = lock_blame(&session.blame).to_json();
        let (state, sv) = encode_state_in(&trx);
        (state, sv, text, line_authors)
    };
    let ast = super::ast::parse_markdown(&text);
    service::persist_ast_and_bump_version(&session.db, wiki_id, actor_id, &text, ast, crdt_state, state_vector, session.update_count, Some(line_authors))
        .await
        .map_err(|e| format!("{e}"))
}

// ---------- 帧构造 ----------

fn build_sync_step2(diff: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + diff.len());
    out.push(0);
    out.push(2);
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(diff.len() as u16).to_be_bytes());
    out.extend_from_slice(diff);
    out
}

fn extract_update(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 2 {
        return None;
    }
    if data[0] == 0 && data[1] == 1 { Some(data[2..].to_vec()) } else { None }
}

fn build_error_msg(msg: &str) -> Vec<u8> {
    let body = serde_json::json!({"type":"error","message":msg}).to_string().into_bytes();
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(5);
    out.extend_from_slice(&body);
    out
}

/// [6] = perm_changed { write: bool, initial: bool }
/// initial=true 表示握手时的初始权限帧（前端静默处理，不弹 toast）
fn build_perm_frame(write: bool, initial: bool) -> Vec<u8> {
    let body = serde_json::json!({"type":"perm_changed","write":write,"initial":initial}).to_string().into_bytes();
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(6);
    out.extend_from_slice(&body);
    out
}

/// [7] = evicted
fn build_evict_frame() -> Vec<u8> {
    let body = serde_json::json!({"type":"evicted"}).to_string().into_bytes();
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(7);
    out.extend_from_slice(&body);
    out
}

// ---------- JWT auth ----------

#[derive(Debug, Deserialize)]
struct AuthFrame {
    #[serde(rename = "type")]
    _t: String,
    token: Option<String>,
    /// 可选 API Key 认证（mcp-adapter 等机器客户端没有 JWT，与 HTTP 侧 X-API-Key 同源）。
    api_key: Option<String>,
    /// 可选客户端标识：`"agent"` 表示该连接来自 AI agent（只写 MD_ROOT 镜像，
    /// 需要服务端在同一事务内同步 PM_ROOT）。人类编辑器不带此字段。
    client: Option<String>,
}

async fn resolve_auth(text: &str, state: &AppState) -> Result<(Uuid, bool, bool), String> {
    let frame: AuthFrame = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let is_agent = frame.client.as_deref() == Some("agent");
    if let Some(key) = frame.api_key.as_deref() {
        // 与 HTTP 侧 try_api_key 同一校验入口,错误文案对齐
        let user = crate::modules::auth::api_keys_service::verify_api_key(&state.db, key)
            .await
            .map_err(|_| "API Key 无效或已失效".to_string())?
            .user;
        let is_super = user.system_role == "super_admin";
        return Ok((user.id, is_super, is_agent));
    }
    let (user_id, is_super) = parse_auth_jwt(frame.token.as_deref(), &state.config)?;
    Ok((user_id, is_super, is_agent))
}

fn parse_auth_jwt(token: Option<&str>, config: &crate::config::Config) -> Result<(Uuid, bool), String> {
    let token = token.ok_or("缺少 token")?;
    let mut validation = Validation::default();
    validation.set_audience(&["api"]);
    let token_data = jwt_decode::<serde_json::Value>(token, &DecodingKey::from_secret(config.jwt_secret.as_bytes()), &validation).map_err(|e| format!("token 无效: {e}"))?;
    let user_id: Uuid = token_data
        .claims
        .get("user_id")
        .or_else(|| token_data.claims.get("sub"))
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or("token 中无 user_id")?;
    // 超管旁路:与 HTTP 侧 check_user_permission 一致,对所有文档全权
    let is_super = token_data.claims.get("system_role").and_then(|v| v.as_str()) == Some("super_admin");
    Ok((user_id, is_super))
}
