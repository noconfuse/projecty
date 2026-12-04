use super::annotations;
use super::collab::ws_handler;
use super::files;
use super::folders;
use super::handlers;
use super::images;
use super::manual;
use super::version_handlers;
use crate::state::AppState;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{delete, get, patch, post},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/wikis", get(handlers::list).post(handlers::create))
        .route("/wikis/search", get(handlers::search))
        // 首页聚合:授予我的 + 人身相关信号 + 最近 + 部门动态,一次取回(替代前端三趟 list)
        .route("/wikis/home", get(handlers::home))
        .route("/wikis/{wiki_id}", get(handlers::detail).patch(handlers::update).delete(handlers::delete))
        .route("/wikis/{wiki_id}/content", get(handlers::read_content).patch(handlers::update_content))
        .route("/wikis/{wiki_id}/export", get(handlers::export))
        // 反向链接：哪些文档引用了这篇（docs/15 §8）。数据由保存时的 refresh_references 落表。
        .route("/wikis/{wiki_id}/backlinks", get(handlers::list_backlinks))
        // 反向：哪些文档的正文里提到了这个任务编号（任务页「正文提到」区块）
        .route("/tasks/{task_key}/mentioned-in", get(handlers::list_task_mentions))
        .route("/wikis/{wiki_id}/grants", get(handlers::list_grants).post(handlers::add_grant))
        .route("/wikis/{wiki_id}/grants/{grant_id}/revoke", post(handlers::revoke_grant))
        // 行内批注（标注浮层）：读文档即可标注；解决/删除限作者或文档写权限
        .route("/wikis/{wiki_id}/annotations", get(annotations::list).post(annotations::create))
        .route("/annotations/{annotation_id}/resolve", post(annotations::set_resolved))
        .route("/annotations/{annotation_id}", delete(annotations::delete))
        .route("/wikis/{wiki_id}/versions", get(version_handlers::list).post(version_handlers::create_bookmark))
        .route("/wikis/{wiki_id}/versions/{version_id}", get(version_handlers::detail))
        .route("/wikis/{wiki_id}/versions/{version_id}/content", get(version_handlers::content))
        .route("/wikis/{wiki_id}/versions/{version_id}/restore", post(version_handlers::restore))
        .route("/wiki/collab", get(ws_handler))
        .route("/wiki/folders", get(folders::list).post(folders::create))
        .route("/wiki/folders/{folder_id}", patch(folders::rename).delete(folders::delete))
        // 目录级授权:目录下的文档**继承**它(判定见 service::check_kb_permission)。
        // 项目目录与内置手册目录会被拒(理由见 folders::require_folder_grant_manager)。
        .route("/wiki/folders/{folder_id}/grants", get(folders::list_grants).post(folders::add_grant))
        .route("/wiki/folders/{folder_id}/grants/{grant_id}/revoke", post(folders::revoke_grant))
        .route("/wiki/images", post(images::upload_image).layer(DefaultBodyLimit::max(images::WIKI_IMAGE_MAX_BYTES + 65_536)))
        .route("/wiki/images/{file_id}/content", get(images::image_content))
        .route("/wiki/images/{file_id}", delete(images::delete_image))
        .route("/wiki/files", post(files::upload_file).layer(DefaultBodyLimit::max(files::WIKI_FILE_MAX_BYTES + 65_536)))
        .route("/wiki/files/{file_id}/content", get(files::file_content))
        .route("/wiki/files/{file_id}", delete(files::delete_file))
        // 内置手册的插图:从二进制直接出,不进图床(理由见 manual.rs 文件头第 3 条)
        .route("/wiki/manual-assets/{name}", get(manual::manual_asset))
        // 公开读手册:**不要求登录**(给「把手册发给还没有账号的人」用)。
        // 只认内置文档,其它一律读不到 —— 判据与理由见 manual::public_pages。
        .route("/wiki/public/manual", get(handlers::public_manual))
        // 公开读**普通文档**(visibility='internet'):同样不要求登录。
        // 判据与理由见 manual::public_doc。
        .route("/wiki/public/docs/{wiki_id}", get(handlers::public_doc))
}
