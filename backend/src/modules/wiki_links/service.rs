//! 任务-文档关联服务 (docs/15 一期)。
//! 只支持项目级文档: wiki.scope='project' AND wiki.scope_id=task.project_id。

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use projecty_entity::{project_statuses, task_handovers, task_wiki_links, tasks, wikis};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::application::authz;
use crate::http::extractors::CurrentUser;
use crate::modules::tasks::service::{TaskError, find_task};
use crate::modules::wiki::service::{self as wiki_service, WikiPerm};

#[derive(Debug, thiserror::Error)]
pub enum WikiLinkError {
    #[error("任务或文档不存在")]
    NotFound,
    #[error("没有访问权限")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

fn map_task_err(error: TaskError) -> WikiLinkError {
    match error {
        TaskError::NotFound => WikiLinkError::NotFound,
        TaskError::Database(error) => WikiLinkError::Database(error),
        _ => WikiLinkError::Forbidden,
    }
}

#[derive(Debug, Serialize)]
pub struct TaskWikiLinkView {
    pub link_id: Uuid,
    pub wiki_id: Uuid,
    pub title: String,
    pub kind: String,
    pub version: i32,
    pub last_modified_at: DateTime<Utc>,
    pub linked_by: Uuid,
    pub linked_at: DateTime<Utc>,
    /// direct=本任务直接关联; inherited=沿父链继承自祖先任务 (解除需到 source_task_key 上操作)。
    pub source: String,
    /// 关联物理所在的任务 key; direct 时为本任务。
    pub source_task_key: String,
}

#[derive(Debug, Serialize)]
pub struct WikiTaskLinkView {
    /// task_wiki_links.id —— 手动关联才有；交接单自动关联时为 task_handovers.id
    pub link_id: Uuid,
    pub task_id: Uuid,
    pub task_key: String,
    pub title: String,
    pub status_name: String,
    pub status_category: String,
    pub linked_by: Uuid,
    pub linked_at: DateTime<Utc>,
    /// manual=用户手动关联; handoff=交接单自动关联
    #[serde(default = "default_source")]
    pub source: String,
    /// handoff 时的轮次; manual 时为 null
    pub round_no: Option<i32>,
}

#[allow(dead_code)] // serde 通过 `default = "…"` 路径字符串引用, 反射调用编译器看不到
fn default_source() -> String {
    "manual".to_owned()
}

#[derive(Debug, Deserialize)]
pub struct AddWikiLinkRequest {
    pub wiki_id: Uuid,
}

async fn require_project_role(db: &DatabaseConnection, current_user: &CurrentUser, project_id: Uuid, write: bool) -> Result<(), WikiLinkError> {
    if current_user.system_role.is_super_admin() {
        return Ok(());
    }
    let role = authz::resolve_effective_project_role(db, current_user.user_id, project_id).await?;
    let allowed = if write {
        authz::require_task_write(role).is_ok()
    } else {
        authz::require_project_read(role).is_ok()
    };
    if allowed { Ok(()) } else { Err(WikiLinkError::Forbidden) }
}

/// 父链 (含本任务): 本任务→父→…; 环保护, 父任务已软删即截断。
async fn task_chain(db: &DatabaseConnection, task: &tasks::Model) -> Result<Vec<tasks::Model>, WikiLinkError> {
    let mut chain = vec![task.clone()];
    let mut visited = HashSet::from([task.id]);
    let mut current = task.clone();
    while let Some(parent_id) = current.parent_task_id {
        if !visited.insert(parent_id) {
            break;
        }
        let Some(parent) = tasks::Entity::find_by_id(parent_id).filter(tasks::Column::DeletedAt.is_null()).one(db).await? else {
            break;
        };
        current = parent.clone();
        chain.push(parent);
    }
    Ok(chain)
}

/// 合并直接关联与父链继承: 按 chain 顺序 (本任务→父→…) 输出, 同 wiki 去重 (直接关联优先)。
fn merge_task_links(chain: &[tasks::Model], links: Vec<task_wiki_links::Model>, wiki_map: &HashMap<Uuid, wikis::Model>) -> Vec<TaskWikiLinkView> {
    let mut by_task: HashMap<Uuid, Vec<task_wiki_links::Model>> = HashMap::new();
    for link in links {
        by_task.entry(link.task_id).or_default().push(link);
    }
    let mut seen: HashSet<Uuid> = HashSet::new();
    let mut out = Vec::new();
    for (depth, task) in chain.iter().enumerate() {
        let Some(task_links) = by_task.get(&task.id) else { continue };
        for link in task_links {
            if !seen.insert(link.wiki_id) {
                continue;
            }
            let Some(wiki) = wiki_map.get(&link.wiki_id) else { continue };
            out.push(TaskWikiLinkView {
                link_id: link.id,
                wiki_id: wiki.id,
                title: wiki.title.clone(),
                kind: wiki.kind.clone(),
                version: wiki.version,
                last_modified_at: wiki.last_modified_at,
                linked_by: link.created_by,
                linked_at: link.created_at,
                source: if depth == 0 { "direct".to_owned() } else { "inherited".to_owned() },
                source_task_key: task.task_key.clone(),
            });
        }
    }
    out
}

/// 任务视角: 关联文档列表 (已软删的文档不返回)。含沿父链继承的关联, source 字段区分 direct/inherited。
pub async fn list_task_links(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str) -> Result<Vec<TaskWikiLinkView>, WikiLinkError> {
    let task = find_task(db, task_key, false).await.map_err(map_task_err)?;
    require_project_role(db, current_user, task.project_id, false).await?;
    let chain = task_chain(db, &task).await?;
    let chain_ids: Vec<Uuid> = chain.iter().map(|item| item.id).collect();
    let links = task_wiki_links::Entity::find().filter(task_wiki_links::Column::TaskId.is_in(chain_ids)).all(db).await?;
    if links.is_empty() {
        return Ok(vec![]);
    }
    let wiki_ids: Vec<Uuid> = links.iter().map(|link| link.wiki_id).collect();
    let wiki_map: HashMap<Uuid, wikis::Model> = wikis::Entity::find()
        .filter(wikis::Column::Id.is_in(wiki_ids))
        .filter(wikis::Column::DeletedAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|wiki| (wiki.id, wiki))
        .collect();
    Ok(merge_task_links(&chain, links, &wiki_map))
}

/// 文档视角: 关联任务列表 (已软删的任务不返回)。
/// 合并两类关联:
///   - task_wiki_links → 用户手动关联 (source="manual")
///   - task_handovers  → 交接单自动关联 (source="handoff", 带 round_no)
/// 同一任务同时出现时 manual 优先展示一条(不重复)。
pub async fn list_wiki_task_links(db: &DatabaseConnection, current_user: &CurrentUser, wiki_id: Uuid) -> Result<Vec<WikiTaskLinkView>, WikiLinkError> {
    let wiki = wikis::Entity::find_by_id(wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiLinkError::NotFound)?;
    let can_read = wiki_service::check_user_permission(db, current_user, &wiki, WikiPerm::Read).await.map_err(|error| match error {
        wiki_service::WikiError::Database(error) => WikiLinkError::Database(error),
        _ => WikiLinkError::Forbidden,
    })?;
    if !can_read {
        return Err(WikiLinkError::Forbidden);
    }

    type RawLink = (Uuid, Uuid, chrono::DateTime<Utc>, Uuid, String, Option<i32>);
    // (link_id, task_id, linked_at, linked_by, source, round_no)
    let mut raws: Vec<RawLink> = Vec::new();

    // 1) 手动关联
    for link in task_wiki_links::Entity::find().filter(task_wiki_links::Column::WikiId.eq(wiki_id)).all(db).await? {
        raws.push((link.id, link.task_id, link.created_at, link.created_by, "manual".to_owned(), None));
    }
    // 2) 交接单自动关联
    for h in task_handovers::Entity::find().filter(task_handovers::Column::WikiId.eq(wiki_id)).all(db).await? {
        raws.push((h.id, h.task_id, h.created_at, h.created_by, "handoff".to_owned(), Some(h.round_no)));
    }

    if raws.is_empty() {
        return Ok(vec![]);
    }

    let task_ids: Vec<Uuid> = raws.iter().map(|r| r.1).collect();
    let task_rows = tasks::Entity::find()
        .filter(tasks::Column::Id.is_in(task_ids))
        .filter(tasks::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    let task_map: HashMap<Uuid, tasks::Model> = task_rows.into_iter().map(|task| (task.id, task)).collect();
    let status_ids: Vec<Uuid> = task_map.values().map(|task| task.status_id).collect();
    let status_map: HashMap<Uuid, (String, String)> = if status_ids.is_empty() {
        HashMap::new()
    } else {
        project_statuses::Entity::find()
            .filter(project_statuses::Column::Id.is_in(status_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|status| (status.id, (status.name, status.category)))
            .collect()
    };

    // 同一任务同时有 manual + handoff → 只留 manual (去重)。
    // ⚠️ 用 clone() 而不是 drain(..)：drain 会把 raws 清空，导致 handoff 在第二遍遍历时已经没了。
    let mut seen = HashSet::<Uuid>::new();
    let mut merged: Vec<RawLink> = Vec::new();
    for r in raws.iter().cloned() {
        if r.4 == "manual" {
            seen.insert(r.1);
            merged.push(r);
        }
    }
    for r in raws {
        if !seen.contains(&r.1) {
            merged.push(r);
        }
    }
    raws = merged;

    Ok(raws
        .into_iter()
        .filter_map(|(link_id, task_id, linked_at, linked_by, source, round_no)| {
            let task = task_map.get(&task_id)?;
            let (status_name, status_category) = status_map.get(&task.status_id).cloned().unwrap_or_default();
            Some(WikiTaskLinkView {
                link_id,
                task_id,
                task_key: task.task_key.clone(),
                title: task.title.clone(),
                status_name,
                status_category,
                linked_by,
                linked_at,
                source,
                round_no,
            })
        })
        .collect())
}

/// 建立关联; 重复关联幂等返回已有行。只允许同项目的项目级文档。
pub async fn add_link(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, request: AddWikiLinkRequest) -> Result<TaskWikiLinkView, WikiLinkError> {
    let task = find_task(db, task_key, false).await.map_err(map_task_err)?;
    require_project_role(db, current_user, task.project_id, true).await?;
    let wiki = wikis::Entity::find_by_id(request.wiki_id)
        .filter(wikis::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(WikiLinkError::NotFound)?;
    if wiki.scope != "project" || wiki.scope_id != Some(task.project_id) {
        return Err(WikiLinkError::InvalidInput("只能关联本项目内的文档".to_owned()));
    }
    let txn = db.begin().await?;
    let existing = task_wiki_links::Entity::find()
        .filter(task_wiki_links::Column::TaskId.eq(task.id))
        .filter(task_wiki_links::Column::WikiId.eq(wiki.id))
        .one(&txn)
        .await?;
    let link = match existing {
        Some(link) => link,
        None => {
            let link = task_wiki_links::ActiveModel {
                id: Set(Uuid::now_v7()),
                task_id: Set(task.id),
                wiki_id: Set(wiki.id),
                created_by: Set(current_user.user_id),
                created_at: Set(Utc::now()),
            }
            .insert(&txn)
            .await?;
            write_link_log(&txn, current_user, &task, &wiki, "link", format!("关联文档《{}》到任务 {}", wiki.title, task.task_key)).await?;
            link
        }
    };
    txn.commit().await?;
    Ok(TaskWikiLinkView {
        link_id: link.id,
        wiki_id: wiki.id,
        title: wiki.title,
        kind: wiki.kind,
        version: wiki.version,
        last_modified_at: wiki.last_modified_at,
        linked_by: link.created_by,
        linked_at: link.created_at,
        source: "direct".to_owned(),
        source_task_key: task.task_key.clone(),
    })
}

/// 解除关联。文档已软删时仍允许解挂(活动流历史保留)。
pub async fn remove_link(db: &DatabaseConnection, current_user: &CurrentUser, task_key: &str, wiki_id: Uuid) -> Result<(), WikiLinkError> {
    let task = find_task(db, task_key, false).await.map_err(map_task_err)?;
    require_project_role(db, current_user, task.project_id, true).await?;
    let link = task_wiki_links::Entity::find()
        .filter(task_wiki_links::Column::TaskId.eq(task.id))
        .filter(task_wiki_links::Column::WikiId.eq(wiki_id))
        .one(db)
        .await?
        .ok_or(WikiLinkError::NotFound)?;
    let wiki = wikis::Entity::find_by_id(wiki_id).one(db).await?;
    let txn = db.begin().await?;
    task_wiki_links::Entity::delete_by_id(link.id).exec(&txn).await?;
    let title = wiki.as_ref().map(|w| w.title.clone()).unwrap_or_else(|| "已删除文档".to_owned());
    let version = wiki.as_ref().map(|w| w.version).unwrap_or(0);
    write_unlink_log(&txn, current_user, &task, wiki_id, &title, version).await?;
    txn.commit().await?;
    Ok(())
}

/// 关联/解挂动态: module='wiki', task_id 带上, 任务活动流可见 (docs/15 §6)。
async fn write_link_log<C: sea_orm::ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    task: &tasks::Model,
    wiki: &wikis::Model,
    action: &str,
    summary: String,
) -> Result<(), WikiLinkError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: action.to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: "wiki".to_owned(),
            target_id: Some(wiki.id),
            summary,
            diff: Some(serde_json::json!({})),
            snapshot: Some(serde_json::json!({ "wiki_id": wiki.id, "wiki_title": wiki.title, "version": wiki.version })),
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    Ok(())
}

async fn write_unlink_log<C: sea_orm::ConnectionTrait + Send + Sync>(conn: &C, actor: &CurrentUser, task: &tasks::Model, wiki_id: Uuid, wiki_title: &str, version: i32) -> Result<(), WikiLinkError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "wiki",
            action: "unlink".to_owned(),
            project_id: Some(task.project_id),
            task_id: Some(task.id),
            target_type: "wiki".to_owned(),
            target_id: Some(wiki_id),
            summary: format!("解挂任务 {} 的关联文档《{}》", task.task_key, wiki_title),
            diff: Some(serde_json::json!({})),
            snapshot: Some(serde_json::json!({ "wiki_id": wiki_id, "wiki_title": wiki_title, "version": version })),
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    Ok(())
}
