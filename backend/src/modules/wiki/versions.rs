//! Wiki 版本管理:自动快照(后台 tokio 任务)+ 手动书签 + 回滚(逆向 Update)。

use chrono::{DateTime, Utc};
use projecty_entity::{users, wiki_crdt, wiki_versions, wikis};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use uuid::Uuid;
use yrs::updates::decoder::Decode;
use yrs::{GetString, ReadTxn, Text as _, Transact};

use crate::http::extractors::CurrentUser;
use crate::modules::wiki::crdt::encode_state;

use super::ast::{extract_plain_text, parse_markdown};
use super::blame;
use super::service::WikiError;

// ---------- 数据结构 ----------

#[derive(Debug, Clone, Serialize)]
pub struct VersionView {
    pub id: Uuid,
    pub wiki_id: Uuid,
    pub version_number: i64,
    pub kind: String,
    pub commit_message: Option<String>,
    pub created_by: Uuid,
    /// 修改人显示名。
    /// 为什么由后端解析：普通用户**拉不到用户列表**（`users::service::list_users` 第一行
    /// 就是 `require_admin`），前端没法自己把 `created_by` 换成名字。
    /// 与授权列表的 `grantee_name` 是同一个理由（见 `service.rs::grantee_name`）。
    pub created_by_name: String,
    pub created_at: DateTime<Utc>,
    /// 这一版正文的来源（三值，别只看「有没有原文」）：
    /// - `snapshot`：存快照时就留了 markdown 原文，**准确**；
    /// - `reconstructed`：`markdown_snapshot` 那一列 2026-09-20 才加、**没有回填**，
    ///   只能从 `ast_snapshot` 重建。重建出来的是**纯文本**（丢行内格式 / 表格 / 图片），
    ///   所以它跟一个有原文的版本比，会把「格式差异」也算成改动；
    /// - `empty`：原文为空**且** AST 也是空的 —— 这一版就是空的，不是重建丢的。
    ///
    /// 为什么要跟 `empty` 分开：把空版本标成「重建」，会让「空版本 vs 后面有内容的版本」
    /// 这种对比被误判成「保真度不同、差异偏大」，而它其实一分不差。
    /// 真实 dev 库：196 条版本里 56 条没有原文，其中 18 条其实本来就是空的。
    pub content_source: &'static str,
    /// 该版正文（markdown）。
    /// ⚠️ **默认不返回** —— 只有列表接口带 `with_content=true` 时才有值，
    /// MCP 的 `wiki_list_versions` 走默认，响应体不会多出正文。
    /// 前端拿它算「这一版相对上一版改了多少行」，以及对比弹窗里的逐行差异。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
    /// 这一版正文的**逐行作者**（`{"v":1,"hash":"…","runs":[{"u":"<uuid>|null","t":<秒>|null,"n":<行数>}]}`）。
    /// 按行展开后与 `markdown` 的行**一一对应**（第 i 行归第 i 个作者）。
    ///
    /// 为什么必须由后端在**改动发生时**记：快照存的是纯文本、文本里没有作者；
    /// 带作者的那份协同数据只留最新一份；`yrs` 的公开接口也读不出 item 归属。
    /// 详见 `blame.rs` 的模块注释。
    ///
    /// ⚠️ 只在 `content_source == "snapshot"`（这一版有**原文**）时才有值：
    /// 重建版的正文是从 AST 拼出来的，行数与当时不一致，标注会整体错位，宁可整版不给。
    /// 没记到的行 `u` 为 `null`（未标注）。
    /// 与 `markdown` 一样，只有 `with_content=true` 时才返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_authors: Option<Value>,
    /// `line_authors` 里出现的用户 id → 显示名。只有带 `line_authors` 时才有值。
    /// 与 `created_by_name` 同一个理由：普通用户**拉不到用户列表**
    /// （`users::service::list_users` 第一行就是 `require_admin`），前端没法自己把 id 换成人名。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_names: Option<HashMap<String, String>>,
}

/// 批量解析用户显示名（一条 `IN (...)` 查完，不做 N+1）。
/// 查不到的（已删除/已停用）回退成「已删除用户」，与 `grantee_name` 口径一致。
async fn display_names(db: &DatabaseConnection, ids: &[Uuid]) -> Result<HashMap<Uuid, String>, WikiError> {
    let mut unique: Vec<Uuid> = ids.to_vec();
    unique.sort();
    unique.dedup();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = users::Entity::find().filter(users::Column::Id.is_in(unique)).all(db).await?;
    Ok(rows
        .into_iter()
        .map(|u| {
            let name = if u.display_name.trim().is_empty() { u.account } else { u.display_name };
            (u.id, name)
        })
        .collect())
}

fn name_of(names: &HashMap<Uuid, String>, id: Uuid) -> String {
    names.get(&id).cloned().unwrap_or_else(|| "已删除用户".to_owned())
}

// ---------- 手动书签 ----------

pub async fn create_bookmark(db: &DatabaseConnection, wiki_id: Uuid, actor: &CurrentUser, commit_message: Option<String>) -> Result<VersionView, WikiError> {
    let wiki = wikis::Entity::find()
        .filter(wikis::Column::Id.eq(wiki_id))
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;

    let crdt_row = wiki_crdt::Entity::find_by_id(wiki_id).one(db).await?.ok_or(WikiError::Crdt("真源不存在".into()))?;

    // 渲染当前 AST
    let doc = yrs::Doc::new();
    let mut trx = doc.transact_mut();
    let update = yrs::Update::decode_v1(&crdt_row.crdt_state).map_err(|e| WikiError::Crdt(format!("真源解码失败: {e}")))?;
    let _ = trx.apply_update(update);
    drop(trx);
    let trx = doc.transact();
    let text = trx.get_text("content").map(|t| t.get_string(&trx)).unwrap_or_default();
    let ast = parse_markdown(&text);

    // 版本号 = 当前 wiki.version
    let version_number = wiki.version as i64;
    let now = Utc::now();
    // 显示名在事务外先查好（事务里没必要再查一次）
    let actor_names = display_names(db, &[actor.user_id]).await?;
    let actor_name = name_of(&actor_names, actor.user_id);
    // 逐行作者：把「当前正文那份」抄进这一版。指纹对不上（两边不同步）就整版不标。
    let line_authors = blame::carry_over(crdt_row.line_authors.as_ref(), &text);

    let txn = db.begin().await?;

    // 幂等: 当前版本已有快照(如 auto_snapshot)时升级为书签, 避免撞 (wiki_id, version_number) 唯一键
    if let Some(existing) = wiki_versions::Entity::find()
        .filter(wiki_versions::Column::WikiId.eq(wiki_id))
        .filter(wiki_versions::Column::VersionNumber.eq(version_number))
        .one(&txn)
        .await?
    {
        let mut am: wiki_versions::ActiveModel = existing.into();
        am.kind = Set("bookmark".to_owned());
        if commit_message.is_some() {
            am.commit_message = Set(commit_message);
        }
        am.created_by = Set(actor.user_id);
        let updated = am.update(&txn).await?;
        txn.commit().await?;
        return Ok(to_view(updated, actor_name, false, &actor_names));
    }

    let version = wiki_versions::ActiveModel {
        id: Set(Uuid::now_v7()),
        wiki_id: Set(wiki_id),
        version_number: Set(version_number),
        kind: Set("bookmark".to_owned()),
        ast_snapshot: Set(ast),
        markdown_snapshot: Set(text),
        commit_message: Set(commit_message),
        created_by: Set(actor.user_id),
        created_at: Set(now),
        line_authors: Set(line_authors),
    };
    let inserted = version.insert(&txn).await?;

    // 写操作日志
    crate::modules::audit::writer::insert(
        &txn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: "version_bookmark".to_owned(),
            project_id: wiki.scope_id,
            task_id: None,
            target_type: "wiki".to_owned(),
            target_id: Some(wiki_id),
            summary: format!("Wiki 书签 v{}: {}", version_number, wiki.title),
            diff: Some(serde_json::json!({})),
            snapshot: None,
            output_snapshot: serde_json::to_value(&inserted).ok(),
            result: None,
        },
    )
    .await?;
    txn.commit().await?;

    Ok(to_view(inserted, actor_name, false, &actor_names))
}

// ---------- 自动快照 ----------

pub async fn auto_snapshot(db: &DatabaseConnection, wiki_id: Uuid, actor_id: Uuid) -> Result<Option<VersionView>, WikiError> {
    let wiki = wikis::Entity::find()
        .filter(wikis::Column::Id.eq(wiki_id))
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;

    let crdt_row = wiki_crdt::Entity::find_by_id(wiki_id).one(db).await?.ok_or(WikiError::Crdt("真源不存在".into()))?;

    // 检查最近一个 auto_snapshot 的版本号,避免重复
    let latest_snapshot = wiki_versions::Entity::find()
        .filter(wiki_versions::Column::WikiId.eq(wiki_id))
        .filter(wiki_versions::Column::Kind.eq("auto_snapshot"))
        .order_by_desc(wiki_versions::Column::VersionNumber)
        .one(db)
        .await?;

    let current_version = wiki.version as i64;
    if let Some(last) = &latest_snapshot
        && last.version_number == current_version
    {
        return Ok(None);
    }

    let doc = yrs::Doc::new();
    let mut trx = doc.transact_mut();
    let update = yrs::Update::decode_v1(&crdt_row.crdt_state).map_err(|e| WikiError::Crdt(format!("真源解码失败: {e}")))?;
    let _ = trx.apply_update(update);
    drop(trx);
    let trx = doc.transact();
    let text = trx.get_text("content").map(|t| t.get_string(&trx)).unwrap_or_default();
    let ast = parse_markdown(&text);

    let now = Utc::now();
    let actor_names = display_names(db, &[actor_id]).await?;
    let actor_name = name_of(&actor_names, actor_id);
    // 逐行作者：把「当前正文那份」抄进这一版（自动快照只是**定时**触发，内容与作者无关）。
    let line_authors = blame::carry_over(crdt_row.line_authors.as_ref(), &text);
    let txn = db.begin().await?;
    let version = wiki_versions::ActiveModel {
        id: Set(Uuid::now_v7()),
        wiki_id: Set(wiki_id),
        version_number: Set(current_version),
        kind: Set("auto_snapshot".to_owned()),
        ast_snapshot: Set(ast),
        markdown_snapshot: Set(text),
        commit_message: Set(None),
        created_by: Set(actor_id),
        created_at: Set(now),
        line_authors: Set(line_authors),
    };
    let inserted = version.insert(&txn).await?;
    txn.commit().await?;

    Ok(Some(to_view(inserted, actor_name, false, &actor_names)))
}

// ---------- 回滚 ----------

pub async fn restore_to_version(db: &DatabaseConnection, wiki_id: Uuid, target_version_id: Uuid, actor: &CurrentUser) -> Result<WikiDetailAfterRestore, WikiError> {
    let wiki = wikis::Entity::find()
        .filter(wikis::Column::Id.eq(wiki_id))
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)?;

    let target = wiki_versions::Entity::find_by_id(target_version_id).one(db).await?.ok_or(WikiError::NotFound)?;

    let crdt_row = wiki_crdt::Entity::find_by_id(wiki_id).one(db).await?.ok_or(WikiError::Crdt("真源不存在".into()))?;

    // 从目标快照取 Markdown 源文本: 优先原文快照; 旧快照(无原文)降级为 AST 重建(有损)
    let target_markdown = if target.markdown_snapshot.is_empty() {
        ast_to_markdown(&target.ast_snapshot)
    } else {
        target.markdown_snapshot.clone()
    };
    // 逐行作者：回滚后的正文**就是目标那一版的正文**，所以目标版记着的话直接搬过来。
    // （行数/指纹对不上就整版不标 —— 回滚是「恢复内容」，不是「谁写的」。）
    let line_authors = blame::carry_over(target.line_authors.as_ref(), &target_markdown);
    let target_doc = yrs::Doc::new();
    let target_text = target_doc.get_or_insert_text("content");
    let mut trx = target_doc.transact_mut();
    target_text.insert(&mut trx, 0, &target_markdown);
    drop(trx);
    let (new_crdt_state, new_state_vector) = encode_state(&target_doc);

    let new_ast = parse_markdown(&target_markdown);
    let new_version = wiki.version + 1;
    let now = Utc::now();

    let txn = db.begin().await?;

    // 更新 wikis 表
    let mut active: wikis::ActiveModel = wiki.clone().into();
    active.content_ast = Set(Some(new_ast.clone()));
    // 搜索索引只存纯文本(与 create/save 路径一致), 不含 markdown 链接语法噪声
    active.search_vector = Set(Some(extract_plain_text(&new_ast)));
    active.version = Set(new_version);
    active.last_modified_by = Set(Some(actor.user_id));
    active.last_modified_at = Set(now);
    active.update(&txn).await?;

    // 更新 wiki_crdt 表
    let mut crdt_active: wiki_crdt::ActiveModel = crdt_row.clone().into();
    crdt_active.crdt_state = Set(new_crdt_state.clone());
    crdt_active.state_vector = Set(new_state_vector.clone());
    crdt_active.update_count = Set(0);
    crdt_active.line_authors = Set(line_authors.clone());
    crdt_active.updated_at = Set(now);
    crdt_active.update(&txn).await?;

    // 反链输入侧：回滚**换掉了正文** ⇒ 引用行必须跟着重建，与 `service::update_content` /
    // `persist_ast_and_bump_version` 同款。
    // ⚠️ 这是**第三条**会改正文的路径，此前漏挂 —— 表现是回滚后「被引用于 N 篇」（`list_backlinks`）
    //    与任务页「正文提到」（`list_task_mentions`）留下**幽灵条目或漏条目**：
    //    回滚到没有该链接的旧版 ⇒ 反链里那篇还在；回滚到有链接的旧版 ⇒ 反链里反而没有。
    //    （`docs/15` §9.3 当时只写了「两条保存路径都调」。）
    // ⚠️ 有意**忽略返回值**（新出现的 @人）：回滚是「恢复内容」，不是「刚提到了谁」——
    //    接上它会对「旧版本里有 @某人、当前版本没有」的那个人**重复发一次通知**。
    let _ = super::service::refresh_references(&txn, wiki_id, &target_markdown).await?;

    // 记录 rollback 版本
    let rollback_version = wiki_versions::ActiveModel {
        id: Set(Uuid::now_v7()),
        wiki_id: Set(wiki_id),
        version_number: Set(new_version as i64),
        kind: Set("rollback".to_owned()),
        ast_snapshot: Set(new_ast.clone()),
        markdown_snapshot: Set(target_markdown.clone()),
        commit_message: Set(Some(format!("回滚到 v{}", target.version_number))),
        created_by: Set(actor.user_id),
        created_at: Set(now),
        line_authors: Set(line_authors),
    };
    rollback_version.insert(&txn).await?;

    crate::modules::audit::writer::insert(
        &txn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: "version_restore".to_owned(),
            project_id: wiki.scope_id,
            task_id: None,
            target_type: "wiki".to_owned(),
            target_id: Some(wiki_id),
            summary: format!("Wiki 回滚到 v{}", target.version_number),
            diff: Some(serde_json::json!({})),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    txn.commit().await?;

    Ok(WikiDetailAfterRestore {
        wiki_id,
        new_version,
        crdt_state: new_crdt_state,
        state_vector: new_state_vector,
        content_ast: new_ast,
        markdown: target_markdown,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct WikiDetailAfterRestore {
    pub wiki_id: Uuid,
    pub new_version: i32,
    pub crdt_state: Vec<u8>,
    pub state_vector: Vec<u8>,
    pub content_ast: Value,
    /// 回滚后的 markdown 原文: 前端用它重灌编辑器, 避免经 content_ast 有损还原
    pub markdown: String,
}

// ---------- 列表 ----------

/// 版本列表（最新在前）。
///
/// `with_content` = 是否带上每版正文：前端要用它算「这一版相对上一版改了多少行」。
/// 不带时 `markdown` 是 `None` 且**不序列化** —— MCP 的 `wiki_list_versions` 走默认，
/// 响应体一个字节都不变。
///
/// ⚠️ 排序是 `(created_at, version_number)` 双键：`created_at` 理论上可能撞（同一批插入），
///    加版本号做 tie-break 让顺序稳定 —— 前端「相邻两版」的配对依赖这个顺序。
pub async fn list_versions(db: &DatabaseConnection, wiki_id: Uuid, with_content: bool, page: u64, page_size: u64) -> Result<VersionListResponse, WikiError> {
    let page = page.max(1);
    let page_size = page_size.clamp(1, 100);
    let total = wiki_versions::Entity::find().filter(wiki_versions::Column::WikiId.eq(wiki_id)).count(db).await?;
    let rows = wiki_versions::Entity::find()
        .filter(wiki_versions::Column::WikiId.eq(wiki_id))
        .order_by_desc(wiki_versions::Column::CreatedAt)
        .order_by_desc(wiki_versions::Column::VersionNumber)
        .offset((page - 1) * page_size)
        .limit(page_size + 1)
        .all(db)
        .await?;
    let has_more = rows.len() > page_size as usize;
    let rows = rows.into_iter().take(page_size as usize).collect::<Vec<_>>();

    // 显示名**一次查完**（一条 `IN (...)`）：创建者 + 每版逐行作者里出现的人。
    // 不 `with_content` 时后者根本不会出现在响应里，就别多查。
    let mut ids: Vec<Uuid> = rows.iter().map(|r| r.created_by).collect();
    if with_content {
        for r in &rows {
            if let Some(v) = r.line_authors.as_ref() {
                ids.extend(blame::author_ids(v));
            }
        }
    }
    let names = display_names(db, &ids).await?;
    let items = rows
        .into_iter()
        .map(|m| {
            let name = name_of(&names, m.created_by);
            to_view(m, name, with_content, &names)
        })
        .collect();
    Ok(VersionListResponse {
        items,
        page,
        page_size,
        has_more,
        total,
    })
}

/// 版本列表分页响应：`items` 最新在前，`has_more` = 还有更早的版本。
#[derive(Debug, Serialize)]
pub struct VersionListResponse {
    pub items: Vec<VersionView>,
    pub page: u64,
    pub page_size: u64,
    pub has_more: bool,
    pub total: u64,
}

pub async fn get_version(db: &DatabaseConnection, wiki_id: Uuid, version_id: Uuid) -> Result<wiki_versions::Model, WikiError> {
    wiki_versions::Entity::find_by_id(version_id)
        .filter(wiki_versions::Column::WikiId.eq(wiki_id))
        .one(db)
        .await?
        .ok_or(WikiError::NotFound)
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionContentView {
    pub version_id: Uuid,
    pub version_number: i64,
    pub content: String,
}

/// 读取历史版本的 Markdown 正文:优先原文快照,旧快照降级为 ast_snapshot 还原,面向 agent / MCP 场景。
pub async fn version_content(db: &DatabaseConnection, wiki_id: Uuid, version_id: Uuid) -> Result<VersionContentView, WikiError> {
    let v = get_version(db, wiki_id, version_id).await?;
    let content = if v.markdown_snapshot.is_empty() { ast_to_markdown(&v.ast_snapshot) } else { v.markdown_snapshot };
    Ok(VersionContentView {
        version_id: v.id,
        version_number: v.version_number,
        content,
    })
}

// ---------- 工具 ----------

/// `names` 是「用户 id → 显示名」的批量查询结果，供 `created_by_name` 和
/// `author_names`（逐行作者里出现的人）共用 —— 调用方一次查完，这里不碰数据库。
fn to_view(m: wiki_versions::Model, created_by_name: String, with_content: bool, names: &HashMap<Uuid, String>) -> VersionView {
    let wiki_versions::Model {
        id,
        wiki_id,
        version_number,
        kind,
        ast_snapshot,
        markdown_snapshot,
        commit_message,
        created_by,
        created_at,
        line_authors,
    } = m;
    // 与 `version_content` 同一口径：旧快照没有原文时降级 AST 重建（有损）。
    let has_text = !markdown_snapshot.is_empty();
    let has_blocks = ast_snapshot.as_array().is_some_and(|blocks| !blocks.is_empty());
    let markdown = with_content.then(|| if has_text { markdown_snapshot } else { ast_to_markdown(&ast_snapshot) });
    let content_source = if has_text {
        "snapshot"
    } else if has_blocks {
        "reconstructed"
    } else {
        "empty"
    };
    // 逐行作者只在「**有原文**（行数确定）且调用方要正文」时才给。
    // 重建版的正文是从 AST 拼出来的，行数与当时不一致 ⇒ 给了就是错标。
    let line_authors = if with_content && has_text { line_authors } else { None };
    // 「id → 人名」只在这版**真的带逐行作者**时才有值：没标注就没东西可显示，
    // 多发一份名字表只是白占响应体。查不到的（已删除用户）走与 `created_by_name` 同一个回退。
    let author_names = line_authors
        .as_ref()
        .map(|v| blame::author_ids(v).into_iter().map(|id| (id.to_string(), name_of(names, id))).collect::<HashMap<String, String>>());
    VersionView {
        id,
        wiki_id,
        version_number,
        kind,
        commit_message,
        created_by,
        created_by_name,
        created_at,
        content_source,
        markdown,
        line_authors,
        author_names,
    }
}

fn ast_to_markdown(ast: &Value) -> String {
    let mut out = String::new();
    if let Some(arr) = ast.as_array() {
        for block in arr {
            if let Some(obj) = block.as_object() {
                let t = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match t {
                    "heading" => {
                        let level = obj.get("level").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                        let text = obj.get("text").and_then(|v| v.as_str()).unwrap_or("");
                        out.push_str(&format!("{} {}\n\n", "#".repeat(level), text));
                    }
                    "paragraph" => {
                        let text = obj.get("text").and_then(|v| v.as_str()).unwrap_or("");
                        out.push_str(&format!("{text}\n\n"));
                    }
                    "code_block" => {
                        let content = obj.get("content").and_then(|v| v.as_str()).unwrap_or("");
                        out.push_str(&format!("```\n{content}\n```\n\n"));
                    }
                    "blockquote" => {
                        let text = obj.get("text").and_then(|v| v.as_str()).unwrap_or("");
                        for line in text.split('\n') {
                            out.push_str(&format!("> {line}\n"));
                        }
                        out.push('\n');
                    }
                    "ordered_list" | "unordered_list" => {
                        let ordered = t == "ordered_list";
                        if let Some(items) = obj.get("items").and_then(|v| v.as_array()) {
                            for (i, item) in items.iter().enumerate() {
                                let text = item.as_str().unwrap_or("");
                                let marker = if ordered { format!("{}.", i + 1) } else { "-".into() };
                                out.push_str(&format!("{marker} {text}\n"));
                            }
                        }
                        out.push('\n');
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

// ---------- 后台自动快照任务 ----------

pub fn spawn_auto_snapshot_task(db: DatabaseConnection, interval_secs: u64, user_id: Uuid) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
        ticker.tick().await; // 跳过首次立即触发
        loop {
            ticker.tick().await;
            let Ok(all_wikis) = wikis::Entity::find().filter(wikis::Column::DeletedAt.is_null()).all(&db).await else {
                continue;
            };

            for wiki in all_wikis {
                if let Err(e) = auto_snapshot(&db, wiki.id, user_id).await {
                    tracing::warn!(?e, wiki_id = %wiki.id, "auto snapshot fail");
                }
            }
        }
    });
}
