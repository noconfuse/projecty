use crate::application::authz;
use crate::common::{like_pattern, snippet_around};
use crate::http::extractors::CurrentUser;
use projecty_entity::{departments, projects, tasks, users};
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    sea_query::{Expr, ExprTrait, Func, IntoColumnRef, SimpleExpr},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("数据库错误：{0}")]
    Database(#[from] sea_orm::DbErr),
}
#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: String,
}
#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub projects: Vec<ProjectHit>,
    pub tasks: Vec<TaskHit>,
    pub users: Vec<UserView>,
    pub departments: Vec<DepartmentHit>,
}
/// 项目命中:整行扁平展开,JSON 形状与直接返回 Model 一致,仅新增 snippet 字段。
#[derive(Debug, Serialize)]
pub struct ProjectHit {
    #[serde(flatten)]
    pub project: projects::Model,
    pub snippet: Option<String>,
}
/// 任务命中:同 ProjectHit。
#[derive(Debug, Serialize)]
pub struct TaskHit {
    #[serde(flatten)]
    pub task: tasks::Model,
    pub snippet: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct UserView {
    pub id: Uuid,
    pub account: String,
    pub display_name: String,
}
#[derive(Debug, Serialize)]
pub struct DepartmentHit {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub parent_id: Option<Uuid>,
}

/// `LOWER(col) LIKE pattern` 简写:大小写不敏感子串匹配(与 wiki::search 同款写法)。
fn lower_like(col: impl IntoColumnRef, pattern: &str) -> SimpleExpr {
    Expr::expr(Func::lower(Expr::col(col))).like(pattern)
}

/// 仅描述命中时返回关键字上下文片段(键/标题命中前端已显眼展示,无需摘要)。
fn desc_snippet(description: Option<&str>, keyword: &str) -> Option<String> {
    let desc = description?;
    desc.to_lowercase().contains(&keyword.to_lowercase()).then(|| snippet_around(desc, keyword))
}

pub async fn search(db: &DatabaseConnection, user: &CurrentUser, query: &SearchQuery) -> Result<SearchResult, SearchError> {
    let q = query.q.trim();
    if q.is_empty() {
        return Ok(SearchResult {
            projects: vec![],
            tasks: vec![],
            users: vec![],
            departments: vec![],
        });
    }
    let pattern = like_pattern(q);
    let ids = if user.system_role.is_super_admin() {
        None
    } else {
        Some(authz::visible_project_ids(db, user.user_id).await?)
    };
    if ids.as_ref().is_some_and(Vec::is_empty) {
        return Ok(SearchResult {
            projects: vec![],
            tasks: vec![],
            users: vec![],
            departments: vec![],
        });
    }
    let mut project_query = projects::Entity::find()
        .filter(projects::Column::DeletedAt.is_null())
        // 描述是 Option<String>:LIKE 遇 NULL 得 NULL 不命中,该 OR 分支自动落空,无需特判。
        .filter(
            Condition::any()
                .add(lower_like(projects::Column::ProjectKey, &pattern))
                .add(lower_like(projects::Column::Name, &pattern))
                .add(lower_like(projects::Column::Description, &pattern)),
        )
        .order_by_desc(projects::Column::UpdatedAt)
        .limit(20);
    let mut task_query = tasks::Entity::find()
        .filter(tasks::Column::DeletedAt.is_null())
        .filter(
            Condition::any()
                .add(lower_like(tasks::Column::TaskKey, &pattern))
                .add(lower_like(tasks::Column::Title, &pattern))
                .add(lower_like(tasks::Column::Description, &pattern)),
        )
        .order_by_desc(tasks::Column::UpdatedAt)
        .limit(50);
    let dept_query = departments::Entity::find()
        .filter(departments::Column::DeletedAt.is_null())
        .filter(
            Condition::any()
                .add(lower_like(departments::Column::Name, &pattern))
                .add(lower_like(departments::Column::Code, &pattern)),
        )
        .order_by_asc(departments::Column::SortOrder)
        .limit(20);
    if let Some(project_ids) = &ids {
        project_query = project_query.filter(projects::Column::Id.is_in(project_ids.clone()));
        task_query = task_query.filter(tasks::Column::ProjectId.is_in(project_ids.clone()));
    }
    let projects: Vec<ProjectHit> = project_query
        .all(db)
        .await?
        .into_iter()
        .map(|project| ProjectHit {
            snippet: desc_snippet(project.description.as_deref(), q),
            project,
        })
        .collect();
    let tasks: Vec<TaskHit> = task_query
        .all(db)
        .await?
        .into_iter()
        .map(|task| TaskHit {
            snippet: desc_snippet(task.description.as_deref(), q),
            task,
        })
        .collect();
    let depts = dept_query.all(db).await?;
    let departments_view = depts
        .into_iter()
        .map(|d| DepartmentHit {
            id: d.id,
            code: d.code,
            name: d.name,
            parent_id: d.parent_id,
        })
        .collect();
    let users = if user.system_role.is_super_admin() {
        users::Entity::find()
            .filter(users::Column::IsActive.eq(true))
            .filter(users::Column::DeletedAt.is_null())
            .filter(Condition::any().add(lower_like(users::Column::Account, &pattern)).add(lower_like(users::Column::DisplayName, &pattern)))
            .limit(20)
            .all(db)
            .await?
            .into_iter()
            .map(|u| UserView {
                id: u.id,
                account: u.account,
                display_name: u.display_name,
            })
            .collect()
    } else {
        vec![]
    };
    Ok(SearchResult {
        projects,
        tasks,
        users,
        departments: departments_view,
    })
}
