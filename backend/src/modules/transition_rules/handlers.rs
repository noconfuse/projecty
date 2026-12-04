use axum::{
    Json,
    extract::{Path, State},
};
use uuid::Uuid;

use crate::{
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::CurrentUser,
    },
    modules::transition_rules::service::{self, MatrixPolicyRequest, TransitionRuleView},
    state::AppState,
};

fn map_error(error: service::RuleError) -> AppError {
    match error {
        service::RuleError::Forbidden => AppError::access_denied("没有该项目的管理权限"),
        service::RuleError::InvalidCategory(cat) => {
            AppError::bad_request(format!("不支持的状态类别「{cat}」，请检查项目的看板列配置"))
        }
        service::RuleError::Database(e) => {
            tracing::error!(?e, "transition_rules operation failed");
            AppError::internal("状态流转规则服务暂时不可用")
        }
    }
}

pub async fn list_project_rules(State(state): State<AppState>, current_user: CurrentUser, Path(project_id): Path<Uuid>) -> Result<Json<ApiEnvelope<Vec<TransitionRuleView>>>, AppError> {
    let rules = service::list_rules(&state.db, &current_user, project_id).await.map_err(map_error)?;
    Ok(success(rules))
}

pub async fn apply_project_matrix_policy(
    State(state): State<AppState>,
    current_user: CurrentUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<MatrixPolicyRequest>,
) -> Result<Json<ApiEnvelope<()>>, AppError> {
    service::apply_matrix_policy(&state.db, &current_user, project_id, req).await.map_err(map_error)?;
    Ok(success(()))
}

pub async fn get_project_matrix_policy(State(state): State<AppState>, Path(project_id): Path<Uuid>) -> Result<Json<ApiEnvelope<MatrixPolicyRequest>>, AppError> {
    let policy = service::get_matrix_policy(&state.db, project_id).await.map_err(map_error)?;
    Ok(success(policy))
}
