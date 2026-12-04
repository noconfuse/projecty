//! 自定义字段：项目级 schema 定义 + 任务级值读写。
use chrono::{DateTime, Utc};
use projecty_entity::{custom_field_definitions, custom_field_values, projects};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    application::{authz, optimistic_lock},
    http::extractors::CurrentUser,
};

#[derive(Debug, thiserror::Error)]
pub enum CustomFieldError {
    #[error("项目不存在")]
    ProjectNotFound,
    #[error("字段不存在")]
    FieldNotFound,
    #[error("任务不存在")]
    TaskNotFound,
    #[error("请求参数无效：{0}")]
    InvalidInput(String),
    #[error("字段 key 已存在")]
    DuplicateKey,
    #[error("没有权限")]
    Forbidden,
    /// 乐观锁：请求基于旧版本，或未携带版本条件（docs/21 D5）。
    #[error("{0}")]
    VersionConflict(String),
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}

/// 把乐观锁失败映射成自定义字段错误（docs/21 第 4 层）。
fn map_lock_error(error: optimistic_lock::LockError) -> CustomFieldError {
    match error {
        optimistic_lock::LockError::NotFound => CustomFieldError::FieldNotFound,
        optimistic_lock::LockError::Missing => CustomFieldError::VersionConflict("缺少版本条件：请先读取最新数据，把 updated_at 原样作为 expected_updated_at 传回".to_owned()),
        optimistic_lock::LockError::Conflict => CustomFieldError::VersionConflict("数据已被他人修改，请重新读取后重试".to_owned()),
        optimistic_lock::LockError::Database(error) => CustomFieldError::Database(error),
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateFieldRequest {
    pub field_key: String,
    pub field_name: String,
    pub field_type: String,
    pub options: Option<Value>,
    pub default_value: Option<Value>,
    pub is_required: Option<bool>,
    pub sort_order: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateFieldRequest {
    pub field_name: Option<String>,
    pub options: Option<Value>,
    pub default_value: Option<Value>,
    pub is_required: Option<bool>,
    pub sort_order: Option<i32>,
    /// 乐观锁：请求方读到的 `updated_at`，原样回传（docs/21 D4）。
    #[serde(default)]
    pub expected_updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct FieldDefinitionView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub field_key: String,
    pub field_name: String,
    pub field_type: String,
    pub options: Option<Value>,
    pub default_value: Option<Value>,
    pub is_required: bool,
    pub sort_order: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertValuesRequest {
    pub values: serde_json::Map<String, Value>,
}

#[derive(Debug, Serialize)]
pub struct TaskFieldValueView {
    pub field_key: String,
    pub field_name: String,
    pub field_type: String,
    pub value: Value,
}

const ALLOWED_TYPES: &[&str] = &["text", "number", "single_select", "multi_select"];

// ——— 辅助 ———

fn validate_field_type(t: &str) -> Result<(), CustomFieldError> {
    if !ALLOWED_TYPES.contains(&t) {
        return Err(CustomFieldError::InvalidInput(format!("field_type 必须是 {:?}", ALLOWED_TYPES)));
    }
    Ok(())
}

fn normalize_key(k: &str) -> Result<String, CustomFieldError> {
    if k.is_empty() || k.len() > 64 {
        return Err(CustomFieldError::InvalidInput("field_key 长度 1-64".into()));
    }
    let normalized: String = k.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if normalized.is_empty() {
        return Err(CustomFieldError::InvalidInput("field_key 必须包含字母或数字".into()));
    }
    Ok(normalized)
}

async fn find_project(db: &DatabaseConnection, project_key: &str) -> Result<projects::Model, CustomFieldError> {
    projects::Entity::find()
        .filter(projects::Column::ProjectKey.eq(project_key))
        .filter(projects::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(CustomFieldError::ProjectNotFound)
}

/// 字段定义属**项目配置**,增删改需要项目管理权限(与 periods / milestones 同口径)。
async fn require_manager(db: &DatabaseConnection, user: &CurrentUser, project_id: Uuid) -> Result<(), CustomFieldError> {
    let role = authz::effective_project_role(db, user.system_role, user.user_id, project_id).await?;
    authz::require_project_manager(role).map_err(|_| CustomFieldError::Forbidden)
}

/// 任务级字段值跟随**任务写权限**(Member 起;Viewer 只能读)。
async fn require_task_write(db: &DatabaseConnection, user: &CurrentUser, project_id: Uuid) -> Result<(), CustomFieldError> {
    let role = authz::effective_project_role(db, user.system_role, user.user_id, project_id).await?;
    authz::require_task_write(role).map_err(|_| CustomFieldError::Forbidden)
}

/// 读字段定义/值只需项目可见性(Viewer 起)。
async fn require_read(db: &DatabaseConnection, user: &CurrentUser, project_id: Uuid) -> Result<(), CustomFieldError> {
    let role = authz::effective_project_role(db, user.system_role, user.user_id, project_id).await?;
    authz::require_project_read(role).map_err(|_| CustomFieldError::Forbidden)
}

/// 审计日志（module='custom_fields'，docs/13 L-6.3）：与写操作同事务调用，字段定义/值变更必须留痕。
#[allow(clippy::too_many_arguments)]
async fn write_cf_log<C: ConnectionTrait + Send + Sync>(
    conn: &C,
    actor: &CurrentUser,
    project_id: Uuid,
    task_id: Option<Uuid>,
    target_type: &str,
    target_id: Option<Uuid>,
    action: &str,
    summary: String,
    diff: Value,
) -> Result<(), CustomFieldError> {
    crate::modules::audit::writer::insert(
        conn,
        actor,
        crate::modules::audit::writer::AuditLogParams {
            module: "custom_fields",
            action: action.to_owned(),
            project_id: Some(project_id),
            task_id,
            target_type: target_type.to_owned(),
            target_id,
            summary,
            diff: Some(diff),
            snapshot: None,
            output_snapshot: None,
            result: None,
        },
    )
    .await?;
    Ok(())
}

// ——— 项目级：字段定义 CRUD ———

pub async fn list_fields(db: &DatabaseConnection, u: &CurrentUser, project_key: &str) -> Result<Vec<FieldDefinitionView>, CustomFieldError> {
    let project = find_project(db, project_key).await?;
    require_read(db, u, project.id).await?;
    let rows = custom_field_definitions::Entity::find()
        .filter(custom_field_definitions::Column::ProjectId.eq(project.id))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .order_by_asc(custom_field_definitions::Column::SortOrder)
        .order_by_asc(custom_field_definitions::Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn create_field(db: &DatabaseConnection, u: &CurrentUser, project_key: &str, req: CreateFieldRequest) -> Result<FieldDefinitionView, CustomFieldError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, u, project.id).await?;
    validate_field_type(&req.field_type)?;
    let field_key = normalize_key(&req.field_key)?;

    let exists = custom_field_definitions::Entity::find()
        .filter(custom_field_definitions::Column::ProjectId.eq(project.id))
        .filter(custom_field_definitions::Column::FieldKey.eq(&field_key))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .one(db)
        .await?;
    if exists.is_some() {
        return Err(CustomFieldError::DuplicateKey);
    }

    let now = Utc::now();
    let txn = db.begin().await?;
    let model = custom_field_definitions::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(project.id),
        field_key: Set(field_key),
        field_name: Set(req.field_name),
        field_type: Set(req.field_type),
        options: Set(req.options),
        default_value: Set(req.default_value),
        is_required: Set(req.is_required.unwrap_or(false)),
        sort_order: Set(req.sort_order.unwrap_or(0)),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&txn)
    .await?;

    write_cf_log(
        &txn,
        u,
        project.id,
        None,
        "custom_field",
        Some(model.id),
        "field_created",
        format!("创建自定义字段「{}」（{}）", model.field_name, model.field_key),
        json!({ "field_key": model.field_key, "field_name": model.field_name, "field_type": model.field_type, "is_required": model.is_required }),
    )
    .await?;
    txn.commit().await?;

    Ok(model.into())
}

pub async fn get_field(db: &DatabaseConnection, u: &CurrentUser, project_key: &str, field_id: Uuid) -> Result<FieldDefinitionView, CustomFieldError> {
    let project = find_project(db, project_key).await?;
    require_read(db, u, project.id).await?;
    let row = custom_field_definitions::Entity::find_by_id(field_id)
        .filter(custom_field_definitions::Column::ProjectId.eq(project.id))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(CustomFieldError::FieldNotFound)?;
    Ok(row.into())
}

pub async fn update_field(db: &DatabaseConnection, u: &CurrentUser, project_key: &str, field_id: Uuid, req: UpdateFieldRequest) -> Result<FieldDefinitionView, CustomFieldError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, u, project.id).await?;
    let existing = custom_field_definitions::Entity::find_by_id(field_id)
        .filter(custom_field_definitions::Column::ProjectId.eq(project.id))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(CustomFieldError::FieldNotFound)?;
    let before = serde_json::to_value(FieldDefinitionView::from(existing.clone())).unwrap_or_default();

    let now = Utc::now();
    let txn = db.begin().await?;
    // 乐观锁：请求基于旧版本时拒绝覆盖（docs/21 第 4 层）。
    optimistic_lock::lock_and_check(&txn, custom_field_definitions::Entity::find_by_id(field_id), req.expected_updated_at)
        .await
        .map_err(map_lock_error)?;
    let mut am: custom_field_definitions::ActiveModel = existing.into();
    am.updated_at = Set(now);
    if let Some(name) = req.field_name {
        am.field_name = Set(name);
    }
    if let Some(opts) = req.options {
        am.options = Set(Some(opts));
    }
    if let Some(def) = req.default_value {
        am.default_value = Set(Some(def));
    }
    if let Some(required) = req.is_required {
        am.is_required = Set(required);
    }
    if let Some(so) = req.sort_order {
        am.sort_order = Set(so);
    }

    let updated = am.update(&txn).await?;
    let after: FieldDefinitionView = updated.into();
    write_cf_log(
        &txn,
        u,
        project.id,
        None,
        "custom_field",
        Some(field_id),
        "field_updated",
        format!("更新自定义字段「{}」（{}）", after.field_name, after.field_key),
        json!({ "before": before, "after": serde_json::to_value(&after).unwrap_or_default() }),
    )
    .await?;
    txn.commit().await?;
    Ok(after)
}

pub async fn delete_field(db: &DatabaseConnection, u: &CurrentUser, project_key: &str, field_id: Uuid) -> Result<(), CustomFieldError> {
    let project = find_project(db, project_key).await?;
    require_manager(db, u, project.id).await?;
    let existing = custom_field_definitions::Entity::find_by_id(field_id)
        .filter(custom_field_definitions::Column::ProjectId.eq(project.id))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(CustomFieldError::FieldNotFound)?;
    let field_key = existing.field_key.clone();
    let field_name = existing.field_name.clone();

    let txn = db.begin().await?;
    let now = Utc::now();
    let mut am: custom_field_definitions::ActiveModel = existing.into();
    am.deleted_at = Set(Some(now));
    am.updated_at = Set(now);
    am.save(&txn).await?;

    custom_field_values::Entity::delete_many().filter(custom_field_values::Column::FieldId.eq(field_id)).exec(&txn).await?;

    write_cf_log(
        &txn,
        u,
        project.id,
        None,
        "custom_field",
        Some(field_id),
        "field_deleted",
        format!("删除自定义字段「{field_name}」（{field_key}）"),
        json!({ "field_key": field_key, "field_name": field_name, "cascade_delete_values": true }),
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

// ——— 任务级：值读写 ———

pub async fn list_task_values(db: &DatabaseConnection, u: &CurrentUser, task_key: &str) -> Result<Vec<TaskFieldValueView>, CustomFieldError> {
    let task = crate::modules::tasks::service::find_task(db, task_key, false).await.map_err(|_| CustomFieldError::TaskNotFound)?;
    require_read(db, u, task.project_id).await?;

    let defs = custom_field_definitions::Entity::find()
        .filter(custom_field_definitions::Column::ProjectId.eq(task.project_id))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .order_by_asc(custom_field_definitions::Column::SortOrder)
        .all(db)
        .await?;

    if defs.is_empty() {
        return Ok(vec![]);
    }

    let field_ids: Vec<Uuid> = defs.iter().map(|d| d.id).collect();
    let values = custom_field_values::Entity::find()
        .filter(custom_field_values::Column::TaskId.eq(task.id))
        .filter(custom_field_values::Column::FieldId.is_in(field_ids))
        .all(db)
        .await?;

    let mut val_map = std::collections::HashMap::new();
    for v in values {
        val_map.insert(v.field_id, v.value);
    }

    Ok(defs
        .into_iter()
        .map(|d| {
            let v = val_map.remove(&d.id).unwrap_or(Value::Null);
            TaskFieldValueView {
                field_key: d.field_key,
                field_name: d.field_name,
                field_type: d.field_type,
                value: v,
            }
        })
        .collect())
}

pub async fn upsert_task_values(db: &DatabaseConnection, u: &CurrentUser, task_key: &str, req: UpsertValuesRequest) -> Result<Vec<TaskFieldValueView>, CustomFieldError> {
    let task = crate::modules::tasks::service::find_task(db, task_key, false).await.map_err(|_| CustomFieldError::TaskNotFound)?;
    require_task_write(db, u, task.project_id).await?;

    let defs = custom_field_definitions::Entity::find()
        .filter(custom_field_definitions::Column::ProjectId.eq(task.project_id))
        .filter(custom_field_definitions::Column::DeletedAt.is_null())
        .all(db)
        .await?;

    let key_to_def: std::collections::HashMap<String, custom_field_definitions::Model> = defs.into_iter().map(|d| (d.field_key.clone(), d)).collect();

    let txn = db.begin().await?;
    let now = Utc::now();

    for (key, value) in &req.values {
        let def = key_to_def.get(key).ok_or_else(|| CustomFieldError::InvalidInput(format!("未知的字段 key: {key}")))?;

        // null = 清空该字段（前端把空输入提交成 null），跳过类型校验；
        // 校验失败的错误用字段名提示（用户不看 field_key）。
        if value.is_null() {
            // ok, clear
        } else if def.field_type == "single_select" {
            if let Some(opts) = &def.options {
                let valid: Vec<&str> = opts.as_array().and_then(|arr| arr.iter().map(|v| v.as_str()).collect::<Option<Vec<_>>>()).unwrap_or_default();
                if let Some(s) = value.as_str()
                    && !valid.is_empty()
                    && !valid.contains(&s)
                {
                    return Err(CustomFieldError::InvalidInput(format!("「{}」的值不在允许选项中", def.field_name)));
                }
            }
        } else if def.field_type == "number" && !value.is_number() {
            return Err(CustomFieldError::InvalidInput(format!("「{}」必须是数字", def.field_name)));
        }

        let existing = custom_field_values::Entity::find()
            .filter(custom_field_values::Column::TaskId.eq(task.id))
            .filter(custom_field_values::Column::FieldId.eq(def.id))
            .one(&txn)
            .await?;

        if let Some(row) = existing {
            let mut am: custom_field_values::ActiveModel = row.into();
            am.value = Set(value.clone());
            am.updated_at = Set(now);
            am.save(&txn).await?;
        } else {
            custom_field_values::ActiveModel {
                id: Set(Uuid::now_v7()),
                task_id: Set(task.id),
                field_id: Set(def.id),
                value: Set(value.clone()),
                created_at: Set(now),
                updated_at: Set(now),
            }
            .insert(&txn)
            .await?;
        }
    }

    let summary = format!("更新任务 {} 的自定义字段（{}）", task.task_key, req.values.keys().map(|k| k.as_str()).collect::<Vec<_>>().join("、"));
    let diff = json!({ "task_key": task.task_key, "values": req.values });
    write_cf_log(&txn, u, task.project_id, Some(task.id), "task", Some(task.id), "values_upserted", summary, diff).await?;

    txn.commit().await?;
    list_task_values(db, u, task_key).await
}

// ——— Into 转换 ———

impl From<custom_field_definitions::Model> for FieldDefinitionView {
    fn from(m: custom_field_definitions::Model) -> Self {
        FieldDefinitionView {
            id: m.id,
            project_id: m.project_id,
            field_key: m.field_key,
            field_name: m.field_name,
            field_type: m.field_type,
            options: m.options,
            default_value: m.default_value,
            is_required: m.is_required,
            sort_order: m.sort_order,
            created_at: m.created_at,
            updated_at: m.updated_at,
        }
    }
}
