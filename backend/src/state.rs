use crate::config::Config;
use crate::modules::auth::login_guard::LoginGuard;
use crate::modules::wiki::collab::SessionRegistry;
use sea_orm::DatabaseConnection;
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub db: DatabaseConnection,
    pub wiki_registry: Arc<SessionRegistry>,
    /// Kill Switch 内存缓存。启动时从 system_settings 读一次, Admin API toggle 时更新。
    pub kill_switch: Arc<RwLock<bool>>,
    /// 登录失败限流（按账号失败计数 + 定时退避）。单实例内存态，重启清零。
    pub login_guard: Arc<LoginGuard>,
}
impl AppState {
    pub fn new(config: Config, db: DatabaseConnection, kill_switch: Arc<RwLock<bool>>) -> Self {
        Self {
            config,
            db,
            wiki_registry: Arc::new(SessionRegistry::new()),
            kill_switch,
            login_guard: Arc::new(LoginGuard::new()),
        }
    }
}
