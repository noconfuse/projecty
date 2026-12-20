use super::handlers;
use crate::state::AppState;
// ⚠️ 不需要 `routing::delete`：`.delete(...)` 是 `MethodRouter` 的**固有方法**
//    （`patch(..).delete(..)` 这种链式写法），多导一个会吃 unused_import 警告。
use axum::{
    Router,
    routing::{get, patch, post},
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users", get(handlers::list).post(handlers::create))
        // ⚠️ 静态段优先于参数段（matchit），所以 `/users/mentionable` 不会被
        //    `/users/{user_id}` 吃掉 —— 和已有的 `/users/import-template` 同理。
        .route("/users/mentionable", get(handlers::mentionable))
        // 「按名字找人」：登录即可（派活查 UUID 用），字段比 /users 窄。
        .route("/users/search", get(handlers::search_people))
        // ⚠️ `delete` 走的是**软删**（`service::delete_user` 置 `deleted_at`），不是 `DELETE FROM`。
        .route("/users/{user_id}", patch(handlers::update).delete(handlers::delete))
        .route("/users/import-template", get(handlers::import_template))
        .route("/users/import", post(handlers::import))
}
