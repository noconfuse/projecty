//! 全局文档模板：列表 / 新建 / 改名改内容 / 删除。
//!
//! ⚠️ 权限判据**只有一处**：`can_edit`。想改「谁能动模板」就只改它，别在 handler 里再写一套。
//!
//! 规则（用户 2026-10-09 拍板「全局共享」）：
//! - 任何登录用户都能**用**（`list` 只要求登录，没有项目/部门边界）；
//! - 超管什么都能改；
//! - 内置模板（`is_builtin`）**只有超管**能动 —— 它随版本走，被别人改掉就回不去了；
//! - 其余模板**创建者本人**或超管能动。
use chrono::{DateTime, Utc};
use projecty_entity::{doc_templates, users};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

use crate::{domain::permissions::SystemRole, http::extractors::CurrentUser};

/// 标题长度上限（前端输入框也按这个限制）
const TITLE_MAX: usize = 100;
/// 模板正文长度上限（够写长 SOP，又不至于把接口撑爆）
const SOURCE_MAX: usize = 100_000;

#[derive(Debug, thiserror::Error)]
pub enum DocTemplateError {
    #[error("模板不存在")]
    NotFound,
    #[error("没有权限修改该模板")]
    Forbidden,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("同名模板已存在")]
    DuplicateTitle,
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

#[derive(Debug, Serialize)]
pub struct DocTemplateView {
    pub id: Uuid,
    pub title: String,
    pub description: Option<String>,
    /// 分类维度（产品资产）：内置模板按用途归类，用户自建恒为「通用」，接口不开放写
    pub category: String,
    pub source: String,
    pub is_builtin: bool,
    pub created_by: Option<Uuid>,
    pub created_by_name: Option<String>,
    /// 由服务端算好，前端别自己推（判据只有 `can_edit` 一处）
    pub can_edit: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateDocTemplateRequest {
    pub title: String,
    pub description: Option<String>,
    pub source: Option<String>,
}

/// 只传要改的字段；`None` = 不动。
#[derive(Debug, Deserialize)]
pub struct UpdateDocTemplateRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    pub source: Option<String>,
}

/// 「这个模板能不能被这个人改」—— 唯一判据。
fn can_edit(current_user: &CurrentUser, template: &doc_templates::Model) -> bool {
    if current_user.system_role == SystemRole::SuperAdmin {
        return true;
    }
    if template.is_builtin {
        return false;
    }
    template.created_by == Some(current_user.user_id)
}

fn normalize_title(raw: &str) -> Result<String, DocTemplateError> {
    let title = raw.trim();
    if title.is_empty() {
        return Err(DocTemplateError::InvalidInput("模板名不能为空".to_owned()));
    }
    if title.chars().count() > TITLE_MAX {
        return Err(DocTemplateError::InvalidInput(format!("模板名不能超过 {TITLE_MAX} 个字")));
    }
    Ok(title.to_owned())
}

fn check_source(source: &str) -> Result<(), DocTemplateError> {
    if source.len() > SOURCE_MAX {
        return Err(DocTemplateError::InvalidInput("模板内容过长".to_owned()));
    }
    Ok(())
}

/// 唯一索引冲突 ⇒ 明确的「同名」提示，而不是一句「数据库错误」。
fn map_insert_error(error: sea_orm::DbErr) -> DocTemplateError {
    match error.sql_err() {
        Some(sea_orm::SqlErr::UniqueConstraintViolation(_)) => DocTemplateError::DuplicateTitle,
        _ => DocTemplateError::Database(error),
    }
}

fn to_view(model: doc_templates::Model, names: &HashMap<Uuid, String>, current_user: &CurrentUser) -> DocTemplateView {
    let can = can_edit(current_user, &model);
    DocTemplateView {
        created_by_name: model.created_by.and_then(|id| names.get(&id).cloned()),
        id: model.id,
        title: model.title,
        description: model.description,
        category: model.category,
        source: model.source,
        is_builtin: model.is_builtin,
        created_by: model.created_by,
        can_edit: can,
        created_at: model.created_at,
        updated_at: model.updated_at,
    }
}

/// 按需把创建者姓名一次查出来（`created_by` 可空且不加外键关系，所以不走 `find_also_related`）。
async fn creator_names(db: &DatabaseConnection, models: &[doc_templates::Model]) -> Result<HashMap<Uuid, String>, DocTemplateError> {
    let ids: Vec<Uuid> = {
        let mut ids: Vec<Uuid> = models.iter().filter_map(|m| m.created_by).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = users::Entity::find().filter(users::Column::Id.is_in(ids)).all(db).await?;
    Ok(rows.into_iter().map(|u| (u.id, u.display_name)).collect())
}

/// 全部模板（全局共享 ⇒ 没有可见性过滤）。
/// 排序：内置在前，再按标题。
pub async fn list(db: &DatabaseConnection, current_user: &CurrentUser) -> Result<Vec<DocTemplateView>, DocTemplateError> {
    let models = doc_templates::Entity::find()
        .order_by_desc(doc_templates::Column::IsBuiltin)
        .order_by_asc(doc_templates::Column::Title)
        .all(db)
        .await?;
    let names = creator_names(db, &models).await?;
    Ok(models.into_iter().map(|m| to_view(m, &names, current_user)).collect())
}

pub async fn create(db: &DatabaseConnection, current_user: &CurrentUser, request: CreateDocTemplateRequest) -> Result<DocTemplateView, DocTemplateError> {
    let title = normalize_title(&request.title)?;
    let source = request.source.unwrap_or_default();
    check_source(&source)?;
    let description = request.description.and_then(|d| {
        let t = d.trim().to_owned();
        if t.is_empty() { None } else { Some(t) }
    });

    let now = Utc::now();
    let model = doc_templates::ActiveModel {
        id: Set(Uuid::new_v4()),
        title: Set(title),
        description: Set(description),
        // 用户自建模板永远归「通用」；分类是内置模板的产品资产维度，不开放写
        category: Set("通用".to_owned()),
        source: Set(source),
        // 用户建的模板永远不是「内置」
        is_builtin: Set(false),
        created_by: Set(Some(current_user.user_id)),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .map_err(map_insert_error)?;

    Ok(to_view(model, &HashMap::new(), current_user))
}

pub async fn update(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid, request: UpdateDocTemplateRequest) -> Result<DocTemplateView, DocTemplateError> {
    let existing = doc_templates::Entity::find_by_id(id).one(db).await?.ok_or(DocTemplateError::NotFound)?;
    if !can_edit(current_user, &existing) {
        return Err(DocTemplateError::Forbidden);
    }

    let mut active: doc_templates::ActiveModel = existing.into();
    if let Some(title) = request.title {
        active.title = Set(normalize_title(&title)?);
    }
    if let Some(description) = request.description {
        let trimmed = description.trim().to_owned();
        active.description = Set(if trimmed.is_empty() { None } else { Some(trimmed) });
    }
    if let Some(source) = request.source {
        check_source(&source)?;
        active.source = Set(source);
    }
    active.updated_at = Set(Utc::now());

    let model = active.update(db).await.map_err(map_insert_error)?;
    let names = creator_names(db, std::slice::from_ref(&model)).await?;
    Ok(to_view(model, &names, current_user))
}

pub async fn delete(db: &DatabaseConnection, current_user: &CurrentUser, id: Uuid) -> Result<(), DocTemplateError> {
    let existing = doc_templates::Entity::find_by_id(id).one(db).await?.ok_or(DocTemplateError::NotFound)?;
    if !can_edit(current_user, &existing) {
        return Err(DocTemplateError::Forbidden);
    }
    doc_templates::Entity::delete_by_id(id).exec(db).await?;
    Ok(())
}
