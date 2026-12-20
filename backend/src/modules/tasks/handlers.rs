use axum::{
    Json,
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, ProjectKey, SessionUser, TaskKey},
    },
    modules::tasks::chain,
    modules::tasks::decomposition,
    modules::tasks::pending_change,
    modules::tasks::schedule_impact,
    modules::tasks::service::{
        self, AddDependencyRequest, AddLabelRequest, CreateTaskRequest, CrossProjectTaskListResponse, CrossProjectTasksQuery, DeleteTaskRequest, DeletedTaskListResponse, ImportTasksRequest,
        LabelLite, ListDeletedTasksQuery, ListTasksQuery, MoveTaskRequest, ProjectDependencyListResponse, TaskDependenciesResponse, TaskListResponse, TaskView, TransitionTaskRequest,
        UpdateTaskRequest,
    },
    state::AppState,
};

fn map_error(error: service::TaskError) -> AppError {
    match error {
        service::TaskError::NotFound => AppError {
            status: axum::http::StatusCode::NOT_FOUND,
            code: "not_found",
            message: "任务或项目不存在".to_owned(),
        },
        service::TaskError::Forbidden => AppError::access_denied("没有当前项目的任务操作权限"),
        service::TaskError::ForbiddenAction(message) => AppError {
            status: axum::http::StatusCode::FORBIDDEN,
            code: "forbidden_action",
            message,
        },
        service::TaskError::InvalidInput(message) => AppError::bad_request(message),
        service::TaskError::Conflict(message) => AppError {
            status: axum::http::StatusCode::CONFLICT,
            code: "conflict",
            message,
        },
        service::TaskError::VersionConflict(message) => AppError {
            status: axum::http::StatusCode::CONFLICT,
            code: "version_conflict",
            message,
        },
        service::TaskError::Database(error) => {
            tracing::error!(?error, "task operation failed");
            AppError::internal("任务服务暂时不可用")
        }
        service::TaskError::Serialization(error) => {
            tracing::error!(?error, "task audit serialization failed");
            AppError::internal("任务操作记录暂时不可用")
        }
    }
}

pub async fn list_chain_templates() -> Json<ApiEnvelope<&'static [chain::ChainTemplate]>> {
    success(chain::list_chain_templates())
}

pub async fn instantiate_task_chain(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Json(request): Json<chain::InstantiateChainRequest>,
) -> Result<Json<ApiEnvelope<chain::InstantiateChainResponse>>, AppError> {
    let response = chain::instantiate_task_chain(&state.db, &current_user, &project_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

/// 拆解计划校验（只读）：助手端拆解图打开时先跑一遍，早发现环/三层/坏引用。
pub async fn validate_decomposition(
    _state: State<AppState>,
    _current_user: CurrentUser,
    Json(plan): Json<decomposition::DecompositionPlan>,
) -> Result<Json<ApiEnvelope<decomposition::ValidateResponse>>, AppError> {
    let response = decomposition::validate(&plan).map_err(map_error)?;
    Ok(success(response))
}

/// 拆解计划确认落库：按计划建任务/子任务/依赖，带整批幂等键。
pub async fn confirm_decomposition(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Json(request): Json<decomposition::ConfirmRequest>,
) -> Result<Json<ApiEnvelope<decomposition::ConfirmResponse>>, AppError> {
    let response = decomposition::confirm(&state.db, &current_user, &project_key, request)
        .await
        .map_err(map_error)?;
    Ok(success(response))
}

pub async fn list_project_tasks(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Query(query): Query<ListTasksQuery>,
) -> Result<Json<ApiEnvelope<TaskListResponse>>, AppError> {
    let response = service::list_project_tasks(&state.db, &current_user, &project_key, &query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn create_project_task(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Json(request): Json<CreateTaskRequest>,
) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::create_project_task(&state.db, &current_user, &project_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn list_cross_project_tasks(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Query(query): Query<CrossProjectTasksQuery>,
) -> Result<Json<ApiEnvelope<CrossProjectTaskListResponse>>, AppError> {
    let response = service::list_cross_project_tasks(&state.db, &current_user, &query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn detail(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::detail(&state.db, &current_user, &task_key).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn defer_task(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::defer_task(&state.db, &current_user, &task_key).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn update(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>, Json(request): Json<UpdateTaskRequest>) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::update(&state.db, &current_user, &task_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn transition(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Json(request): Json<TransitionTaskRequest>,
) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::transition(&state.db, &current_user, &task_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn move_task(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>, Json(request): Json<MoveTaskRequest>) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::move_task(&state.db, &current_user, &task_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn delete(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    request: Option<Json<DeleteTaskRequest>>,
) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::delete(&state.db, &current_user, &task_key, request.map(|Json(value)| value).unwrap_or(DeleteTaskRequest { reason: None }))
        .await
        .map_err(map_error)?;
    Ok(success(serde_json::json!({ "message": "任务已逻辑删除" })))
}

pub async fn restore(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::restore(&state.db, &current_user, &task_key).await.map_err(map_error)?;
    Ok(success(response))
}

/// 彻底删除(仅超管)。默认 dry_run=true 只演习返回清单;真删必须显式传 `dry_run=false`。
pub async fn purge(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Query(query): Query<service::TaskPurgeQuery>,
) -> Result<Json<ApiEnvelope<service::TaskPurgeManifest>>, AppError> {
    let manifest = service::purge(&state.db, &current_user, &task_key, query.dry_run.unwrap_or(true)).await.map_err(map_error)?;
    Ok(success(manifest))
}

pub async fn subtasks(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<Vec<TaskView>>>, AppError> {
    let response = service::subtasks(&state.db, &current_user, &task_key).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn create_subtask(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Json(request): Json<CreateTaskRequest>,
) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::create_subtask(&state.db, &current_user, &task_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn list_project_labels(State(state): State<AppState>, current_user: CurrentUser, Path(project_key): Path<ProjectKey>) -> Result<Json<ApiEnvelope<Vec<LabelLite>>>, AppError> {
    let response = service::list_project_labels(&state.db, &current_user, &project_key).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn add_task_label(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Json(request): Json<AddLabelRequest>,
) -> Result<Json<ApiEnvelope<LabelLite>>, AppError> {
    let response = service::add_task_label(&state.db, &current_user, &task_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn remove_task_label(State(state): State<AppState>, current_user: CurrentUser, Path((task_key, label_id)): Path<(TaskKey, Uuid)>) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    service::remove_task_label(&state.db, &current_user, &task_key, label_id).await.map_err(map_error)?;
    Ok(success(serde_json::json!({ "message": "标签已移除" })))
}

pub async fn list_dependencies(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<TaskDependenciesResponse>>, AppError> {
    let response = service::list_dependencies(&state.db, &current_user, &task_key).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn add_dependency(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Json(mut request): Json<AddDependencyRequest>,
) -> Result<Json<ApiEnvelope<TaskDependenciesResponse>>, AppError> {
    // depends_on_task_key 是请求体里的另一个任务键，同样在入口归一化
    request.depends_on_task_key = TaskKey::normalize(&request.depends_on_task_key);
    let response = service::add_dependency(&state.db, &current_user, &task_key, request).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn remove_dependency(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path((task_key, dependency_id)): Path<(TaskKey, Uuid)>,
    request: Option<Json<DeleteTaskRequest>>,
) -> Result<Json<ApiEnvelope<TaskDependenciesResponse>>, AppError> {
    let reason = request.map(|Json(value)| value).unwrap_or(DeleteTaskRequest { reason: None });
    let response = service::remove_dependency(&state.db, &current_user, &task_key, dependency_id, reason.reason).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn copy_task(State(state): State<AppState>, current_user: CurrentUser, Path(task_key): Path<TaskKey>) -> Result<Json<ApiEnvelope<TaskView>>, AppError> {
    let response = service::copy_task(&state.db, &current_user, &task_key).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn list_deleted_tasks(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Query(query): Query<ListDeletedTasksQuery>,
) -> Result<Json<ApiEnvelope<DeletedTaskListResponse>>, AppError> {
    let response = service::list_deleted_tasks(&state.db, &current_user, &project_key, &query).await.map_err(map_error)?;
    Ok(success(response))
}

/// 全局回收站(跨项目):独立 /recycle-bin 页「任务」tab 的数据源。
pub async fn list_all_deleted_tasks(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Query(query): Query<ListDeletedTasksQuery>,
) -> Result<Json<ApiEnvelope<DeletedTaskListResponse>>, AppError> {
    let response = service::list_all_deleted_tasks(&state.db, &current_user, &query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn list_project_dependencies(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
) -> Result<Json<ApiEnvelope<ProjectDependencyListResponse>>, AppError> {
    let response = service::list_project_dependencies(&state.db, &current_user, &project_key).await.map_err(map_error)?;
    Ok(success(response))
}

/// 排期影响模拟：改这个任务的开始 / 截止，会不会连锁推晚下游。
pub async fn schedule_impact(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(task_key): Path<TaskKey>,
    Query(query): Query<schedule_impact::ScheduleImpactQuery>,
) -> Result<Json<ApiEnvelope<schedule_impact::ScheduleImpact>>, AppError> {
    let response = schedule_impact::compute(&state.db, &current_user, &task_key, query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn export_project_tasks(State(state): State<AppState>, current_user: CurrentUser, Path(project_key): Path<ProjectKey>, Query(query): Query<ListTasksQuery>) -> Result<Response, AppError> {
    let csv = service::export_project_tasks_csv(&state.db, &current_user, &project_key, &query).await.map_err(map_error)?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{project_key}-tasks.csv\"")),
        ],
        csv,
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
pub struct ImportQuery {
    pub dry_run: Option<bool>,
}

pub async fn import_project_tasks(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_key): Path<ProjectKey>,
    Query(q): Query<ImportQuery>,
    Json(req): Json<ImportTasksRequest>,
) -> Result<Json<ApiEnvelope<service::ImportResult>>, AppError> {
    let dry_run = q.dry_run.unwrap_or(false);
    let result = service::import_project_tasks_csv(&state.db, &current_user, &project_key, req, dry_run).await.map_err(map_error)?;
    Ok(success(result))
}

// ---------- L2 高危变更审批（pending_change） ----------
// 三个端点都用 SessionUser（仅 Web 会话可达）：API Key 到不了审批端点，
// 被劫持的无人值守 key 无法自批自审。

// 单条查询对 API Key 也开放（CurrentUser 即可）：无人值守的 Agent 需要轮询自己的单据状态。
pub async fn get_pending_change(State(state): State<AppState>, current_user: CurrentUser, Path(change_id): Path<Uuid>) -> Result<Json<ApiEnvelope<pending_change::PendingChangeView>>, AppError> {
    let view = pending_change::get(&state.db, &current_user, change_id).await.map_err(map_error)?;
    Ok(success(view))
}

pub async fn list_pending_changes(
    State(state): State<AppState>,
    // 列表是只读、且已按「发起人 / 项目负责人 / 超管」收窄 ⇒ 对 API Key 开放，
    // 让桌面端「动态」面板能查自己这一轮挂下的待审批单（审批动作仍仅 Web 会话）。
    current_user: CurrentUser,
    Query(query): Query<pending_change::ListPendingChangesQuery>,
) -> Result<Json<ApiEnvelope<serde_json::Value>>, AppError> {
    let items = pending_change::list(&state.db, &current_user, query).await.map_err(map_error)?;
    Ok(success(serde_json::json!({ "items": items })))
}

pub async fn approve_pending_change(
    State(state): State<AppState>,
    current_user: SessionUser,
    Path(change_id): Path<Uuid>,
    Json(request): Json<pending_change::ResolvePendingChangeRequest>,
) -> Result<Json<ApiEnvelope<pending_change::PendingChangeView>>, AppError> {
    let view = pending_change::approve(&state.db, &current_user.0, change_id, request.note).await.map_err(map_error)?;
    Ok(success(view))
}

pub async fn reject_pending_change(
    State(state): State<AppState>,
    current_user: SessionUser,
    Path(change_id): Path<Uuid>,
    Json(request): Json<pending_change::ResolvePendingChangeRequest>,
) -> Result<Json<ApiEnvelope<pending_change::PendingChangeView>>, AppError> {
    let view = pending_change::reject(&state.db, &current_user.0, change_id, request.note).await.map_err(map_error)?;
    Ok(success(view))
}
