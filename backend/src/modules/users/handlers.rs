use axum::{
    Json,
    body::Body,
    extract::{Multipart, Path, Query, State},
    http::{StatusCode, header},
    response::Response,
};
use uuid::Uuid;

use crate::{
    application::authz,
    http::{
        error::{ApiEnvelope, AppError, success},
        extractors::{CurrentUser, SessionUser},
    },
    modules::users::service::{self, CreateUserRequest, DeleteUserQuery, ImportReport, ListUsersQuery, MentionableListResponse, PeopleListResponse, SearchPeopleQuery, UpdateUserRequest, UserListResponse, UserView},
    state::AppState,
};

/// axum 的 `MultipartError` 的 `Display` 是固定英文，真正原因只在 `source()` 里。
/// 前端 toast 直接显示后端 message，这里技术细节进日志、对用户只给中文结论。
fn map_import_multipart_error(e: axum::extract::multipart::MultipartError, message: &str) -> AppError {
    let source = std::error::Error::source(&e).map(|s| s.to_string()).unwrap_or_default();
    tracing::warn!(%source, "用户导入 multipart 解析失败");
    AppError::bad_request(message)
}

fn map_error(error: service::UserError) -> AppError {
    match error {
        service::UserError::Forbidden => AppError::access_denied("只有超级管理员可以管理用户"),
        service::UserError::NotFound => AppError {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: "用户不存在".to_owned(),
        },
        service::UserError::InvalidInput(message) => AppError::bad_request(message),
        service::UserError::Conflict(message) => AppError {
            status: StatusCode::CONFLICT,
            code: "conflict",
            message,
        },
        service::UserError::Database(error) => {
            tracing::error!(?error, "user operation failed");
            AppError::internal("用户服务暂时不可用")
        }
        service::UserError::Serialization(error) => {
            tracing::error!(?error, "user audit serialization failed");
            AppError::internal("用户操作记录暂时不可用")
        }
        service::UserError::Excel(message) => AppError::bad_request(message),
    }
}

pub async fn list(State(state): State<AppState>, current_user: CurrentUser, Query(query): Query<ListUsersQuery>) -> Result<Json<ApiEnvelope<UserListResponse>>, AppError> {
    let response = service::list_users(&state.db, &current_user, &query).await.map_err(map_error)?;
    Ok(success(response))
}

/// 「可提及的人」：文档正文 `@人` 的候选池（docs/15 §9.7）。
/// ⚠️ 用 `CurrentUser`（只要求已登录），**不能**改成 `require_admin` —— 普通成员写文档也要 @同事。
pub async fn mentionable(State(state): State<AppState>, _current_user: CurrentUser) -> Result<Json<ApiEnvelope<MentionableListResponse>>, AppError> {
    let response = service::list_mentionable_users(&state.db).await.map_err(map_error)?;
    Ok(success(response))
}

/// 「按名字找人」：派活时查 UUID 用。
/// ⚠️ 用 `CurrentUser`（只要求已登录），**不能**改成 `require_admin` —— 普通 PM 派活也要找人；
///    返回的字段也只有 id / 姓名 / 账号，不含系统角色与停用状态。
pub async fn search_people(State(state): State<AppState>, _current_user: CurrentUser, Query(query): Query<SearchPeopleQuery>) -> Result<Json<ApiEnvelope<PeopleListResponse>>, AppError> {
    let response = service::search_people(&state.db, &query).await.map_err(map_error)?;
    Ok(success(response))
}

pub async fn create(State(state): State<AppState>, current_user: SessionUser, Json(request): Json<CreateUserRequest>) -> Result<Json<ApiEnvelope<UserView>>, AppError> {
    let response = service::create_user(
        &state.db,
        Some(&current_user.0),
        service::NewUser {
            account: request.account,
            password: request.password,
            display_name: request.display_name,
            system_role: request.system_role.unwrap_or(crate::domain::permissions::SystemRole::User),
            user_type: request.user_type.unwrap_or_else(|| "human".to_owned()),
            department_ids: request.department_ids.unwrap_or_default(),
        },
    )
    .await
    .map_err(map_error)?;
    // 新账号的密码是管理员刚定的：把该账号上遗留的失败计数/退避清掉。
    // 否则「先连错 5 次 → 再建号/重置密码」会让拿着正确密码的人继续被 429 挡在门外
    // （部署时先在登录页试登、再跑 seed 灌演示账号，就是这个顺序）。
    state.login_guard.clear(&response.account);
    Ok(success(response))
}

pub async fn update(State(state): State<AppState>, current_user: SessionUser, Path(user_id): Path<Uuid>, Json(request): Json<UpdateUserRequest>) -> Result<Json<ApiEnvelope<UserView>>, AppError> {
    let password_reset = request.password.is_some();
    let response = service::update_user(&state.db, &current_user.0, user_id, request).await.map_err(map_error)?;
    // 管理员重置密码 = 旧凭证作废，账号上的退避必须一起清（同 create 的理由）。
    if password_reset {
        state.login_guard.clear(&response.account);
    }
    Ok(success(response))
}

/// 删除用户（**软删**，仅超级管理员）。
/// ⚠️ 用 `SessionUser`（只认浏览器会话 JWT）：身份治理端点**不放给 API Key**，
///    与 create / update 同口径（见 `http/extractors.rs` 的 `SessionUser` 注释）。
pub async fn delete(State(state): State<AppState>, current_user: SessionUser, Path(user_id): Path<Uuid>, Query(query): Query<DeleteUserQuery>) -> Result<Json<ApiEnvelope<()>>, AppError> {
    service::delete_user(&state.db, &current_user.0, user_id, query.reason).await.map_err(map_error)?;
    Ok(success(()))
}

pub async fn import_template(State(_state): State<AppState>, current_user: CurrentUser) -> Result<Response, AppError> {
    authz::require_super_admin(current_user.system_role).map_err(|_| AppError::access_denied("只有超级管理员可以管理用户"))?;
    let bytes = service::build_import_template().map_err(map_error)?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
        // 中文文件名必须走 RFC 5987 的 `filename*=UTF-8''…`;`filename=` 保留 ASCII 兜底
        // (不认 `filename*` 的老客户端至少能存下一个可用的名字)。
        // ⚠️ 前端 `routes/(app)/users/+page.svelte` 的 `anchor.download` 要同步改 —— 两处不一致
        //    会出现「后端叫 A、存下来叫 B」。
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"pujie-users-template.xlsx\"; filename*=UTF-8''%E6%9C%B4%E6%8D%B7-%E5%91%98%E5%B7%A5%E5%AF%BC%E5%85%A5%E6%A8%A1%E6%9D%BF.xlsx",
        )
        .body(Body::from(bytes))
        .map_err(|_| AppError::internal("模板下载暂时不可用"))
}

pub async fn import(State(state): State<AppState>, current_user: SessionUser, mut multipart: Multipart) -> Result<Json<ApiEnvelope<ImportReport>>, AppError> {
    let mut file_bytes: Option<Vec<u8>> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| map_import_multipart_error(error, "文件上传失败，请重试"))?
    {
        if field.name() == Some("file") {
            let bytes = field
                .bytes()
                .await
                .map_err(|error| map_import_multipart_error(error, "文件读取失败，请重试"))?;
            file_bytes = Some(bytes.to_vec());
            break;
        }
    }
    let bytes = file_bytes.ok_or_else(|| AppError::bad_request("需要上传名为 file 的 Excel 文件"))?;
    let rows = service::parse_import_workbook(&bytes).map_err(map_error)?;
    if rows.is_empty() {
        return Err(AppError::bad_request("Excel 中没有可导入的数据行"));
    }
    let report = service::import_users(&state.db, &current_user.0, rows).await.map_err(map_error)?;
    Ok(success(report))
}
