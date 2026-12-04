use anyhow::{Context, Result};
use std::{env, net::SocketAddr, path::PathBuf};

#[derive(Debug, Clone)]
pub struct Config {
    pub bind_host: String,
    pub bind_port: u16,
    pub database_url: String,
    pub jwt_secret: String,
    pub jwt_issuer: String,
    pub access_token_ttl_seconds: u64,
    pub refresh_token_ttl_seconds: u64,
    pub upload_dir: PathBuf,
    pub static_dir: PathBuf,
    /// Web 前端基地址（邮件链接用，如 https://pj.example.com）。自托管部署各实例不同,不硬编码。
    pub web_base_url: Option<String>,
    /// 附件回收「演习模式」:true 时只写日志、不删文件。**默认 true**,
    /// 上线首轮核对日志无误后,用 `PROJECTY_GC_DRY_RUN=0` 关掉。
    pub gc_dry_run: bool,
    /// Demo 模式:启用后中间件会拦截敏感路由。**默认 false**。
    /// 仅在 `--features demo` 构建时存在于二进制中,用户交付不含此字段。
    #[cfg(feature = "demo")]
    pub demo_mode: bool,
    /// 登录页「演示账号」面板的统一密码。与 `demo_accounts` **同时配置**才对外展示;
    /// 任一缺省则端点返回 enabled=false,页面上不出现任何账号信息 —— 用户交付默认就是缺省。
    /// 不挂 demo feature:本地开发构建也要用,且内容由运维显式 opt-in,无默认泄露面。
    pub demo_password: Option<String>,
    /// 登录页展示的演示账号清单,来自 `PROJECTY_DEMO_ACCOUNTS`,
    /// 逗号分隔 `账号:说明`(说明可省),如 `pj_pm:祝遥 · 产品经理,pj_qa:左婷 · 测试`。
    pub demo_accounts: Vec<(String, String)>,
}

/// 附件上传总上限(50MB)与单分片大小(5MB):产品约定直接写死,不走环境变量。
pub const UPLOAD_MAX_BYTES: usize = 52_428_800;
pub const UPLOAD_CHUNK_BYTES: usize = 5_242_880;

/// 后端自身版本：由发布构建通过 `--build-arg PROJECTY_VERSION` 注入 Docker build，
/// Dockerfile 再以同名 env var 传给 cargo。`cargo build` 直接跑时回落 `"dev"`。
pub const SERVER_VERSION: &str = match option_env!("PROJECTY_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => "dev",
};

/// 后端对 projecty 的**最低版本要求** —— 低于此版本会被告知升级。
///
/// 发布构建传法：
///   默认（不传）：MIN_PROJECTY_VERSION = VERSION，force = false → 只 warn 不阻塞
///   `--force-projecty-update`：force = true → 落后 projecty 拒绝执行
///   也可以单独指定：`MIN_PROJECTY_VERSION=v2026.9.20`（随发布构建传入）
pub const MIN_PROJECTY_VERSION: &str = match option_env!("PROJECTY_MIN_PROJECTY_VERSION") {
    Some(v) if !v.is_empty() => v,
    // 没显式传时，等于 SERVER_VERSION 本身（发布构建默认传 VERSION）
    _ => SERVER_VERSION,
};

/// 是否强制更新：发布构建传 `--force-projecty-update` 时 build arg 是 "1" → true。
/// 开发期（cargo build 直接跑）没传 env → false。
pub const FORCE_PROJECTY_UPDATE: bool = {
    match option_env!("PROJECTY_FORCE_PROJECTY_UPDATE") {
        Some(s) => s.len() == 1 && s.as_bytes()[0] == b'1',
        None => false,
    }
};

/// 后端对 MCP Adapter 的**期望版本** —— MCP 和后端同一次发布构建编出来
/// （见 handlers::serve_platform_binary 的「版本无关」注释），所以期望版本就是 SERVER_VERSION，
/// 不需要像 MIN_PROJECTY_VERSION 那样单独指定。
///
/// 消费方是适配器自己：每次被客户端拉起时拿它和本地版本比，落后就原地替换自己
/// （mcp-adapter/src/selfupdate.rs）。后端不需要推、也不需要强制开关。
pub const MCP_ADAPTER_VERSION: &str = SERVER_VERSION;

impl Config {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            bind_host: env::var("PROJECTY_BIND_HOST").unwrap_or_else(|_| "127.0.0.1".to_owned()),
            bind_port: env::var("PROJECTY_BIND_PORT")
                .unwrap_or_else(|_| "8080".to_owned())
                .parse()
                .context("PROJECTY_BIND_PORT must be a valid u16")?,
            database_url: env::var("DATABASE_URL").context("DATABASE_URL is required")?,
            jwt_secret: env::var("JWT_SECRET").context("JWT_SECRET is required")?,
            jwt_issuer: env::var("JWT_ISSUER").unwrap_or_else(|_| "projecty".to_owned()),
            access_token_ttl_seconds: env::var("ACCESS_TOKEN_TTL_SECONDS")
                .unwrap_or_else(|_| "1800".to_owned())
                .parse()
                .context("ACCESS_TOKEN_TTL_SECONDS must be a valid integer")?,
            refresh_token_ttl_seconds: env::var("REFRESH_TOKEN_TTL_SECONDS")
                .unwrap_or_else(|_| "1209600".to_owned())
                .parse()
                .context("REFRESH_TOKEN_TTL_SECONDS must be a valid integer")?,
            upload_dir: env::var("PROJECTY_UPLOAD_DIR").unwrap_or_else(|_| "uploads".to_owned()).into(),
            static_dir: env::var("PROJECTY_STATIC_DIR").unwrap_or_else(|_| "static".to_owned()).into(),
            web_base_url: env::var("PROJECTY_WEB_BASE_URL").ok().filter(|v| !v.trim().is_empty()),
            gc_dry_run: env_flag("PROJECTY_GC_DRY_RUN", true),
            #[cfg(feature = "demo")]
            demo_mode: env_flag("PROJECTY_DEMO_MODE", false),
            demo_password: env::var("PROJECTY_DEMO_PASSWORD").ok().filter(|v| !v.trim().is_empty()),
            demo_accounts: parse_demo_accounts(&env::var("PROJECTY_DEMO_ACCOUNTS").unwrap_or_default()),
        })
    }
    pub fn bind_addr(&self) -> Result<SocketAddr> {
        format!("{}:{}", self.bind_host, self.bind_port)
            .parse()
            .context("PROJECTY_BIND_HOST and PROJECTY_BIND_PORT must form a valid socket address")
    }
}

/// 布尔型环境变量:`1` / `true` / `yes` / `on`(大小写不敏感)= 真,其余 = 假;未设置取默认值。
fn env_flag(name: &str, default: bool) -> bool {
    match env::var(name) {
        Ok(raw) => matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default,
    }
}

/// 解析 `PROJECTY_DEMO_ACCOUNTS`:逗号分隔 `账号:说明`,说明可省;空段跳过。
fn parse_demo_accounts(raw: &str) -> Vec<(String, String)> {
    raw.split(',')
        .filter_map(|entry| {
            let entry = entry.trim();
            if entry.is_empty() {
                return None;
            }
            let (account, label) = entry.split_once(':').unwrap_or((entry, ""));
            Some((account.trim().to_owned(), label.trim().to_owned()))
        })
        .collect()
}
