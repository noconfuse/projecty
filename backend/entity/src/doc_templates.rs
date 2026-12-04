use chrono::{DateTime, Utc};
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 全局文档模板（见迁移 `m20261009_000072_doc_templates` 的文件头）。
///
/// ⚠️ **没有 `project_id` / `department_id`** —— 「全局共享」是这张表的形状，不是一条权限配置。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "doc_templates")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub title: String,
    pub description: Option<String>,
    /// 分类维度（不是归属维度）：内置模板按用途归类，用户自建归「通用」
    pub category: String,
    /// 模板正文（markdown）。新建文档时原样作为初始内容。
    pub source: String,
    /// 随版本内置的 5 条：无创建者，只有超管能改删
    pub is_builtin: bool,
    /// `NULL` = 内置模板（没有「创建者」这个概念）
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
