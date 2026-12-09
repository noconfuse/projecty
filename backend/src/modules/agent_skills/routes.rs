use super::handlers;
use crate::state::AppState;
use axum::{Router, routing::get};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/agent-skills", get(handlers::list_skills))
        .route("/agent-skills/mcp-adapter", get(handlers::download_mcp_adapter))
        .route("/agent-skills/mcp-adapter/version", get(handlers::mcp_adapter_version))
        // 纯 MCP 用户的那一条：同一份脚本，只装插件、不装运行器（见 handlers 上的注释）。
        .route("/agent-skills/mcp/install.sh", get(handlers::mcp_install_script))
        .route("/agent-skills/mcp/install.ps1", get(handlers::mcp_install_ps1))
        // 装完整套件（运行器 + DLL + 插件 + 配置 + 桌面入口）—— /assistant 产品页的下载入口。
        // 同一份脚本，模式注入 all；install.sh / install.ps1 头注释里写的那条路径就是这。
        .route("/agent-skills/projecty/install.sh", get(handlers::install_script))
        .route("/agent-skills/projecty/install.ps1", get(handlers::install_ps1))
        // 卸载：一条命令清掉本脚本装的东西，不用回网站找步骤（见 uninstall.sh 头注释）。
        .route("/agent-skills/uninstall.sh", get(handlers::uninstall_script))
        .route("/agent-skills/uninstall.ps1", get(handlers::uninstall_ps1))
}
