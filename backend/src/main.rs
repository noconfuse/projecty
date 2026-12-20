mod app;
mod application;
mod common;
mod config;
mod domain;
mod http;
mod infrastructure;
mod modules;
mod state;

// docs/21 §6 P0-4「覆盖测试」：真库 + 真并发。仅测试构建编译（纯 bin crate，故挂在这里）。
#[cfg(test)]
mod write_concurrency_tests;

use clap::{Parser, Subcommand};
use projecty_migration::{Migrator, MigratorTrait};

use crate::infrastructure::db::connect_database;
use crate::{config::Config, state::AppState};
use anyhow::Context;
use tokio::net::TcpListener;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(name = "projecty-api", version, about = "Projecty API 服务与运维命令")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 账号运维命令(可在容器内通过 docker exec 执行)
    Admin {
        #[command(subcommand)]
        action: AdminAction,
    },
}

#[derive(Debug, Subcommand)]
enum AdminAction {
    /// 创建超级管理员账号,账号已存在时报错退出
    Create {
        /// 登录账号,2-64 个字符
        #[arg(long)]
        account: String,
        /// 初始密码,8-128 个字符
        #[arg(long)]
        password: String,
        /// 显示名称
        #[arg(long, default_value = "超级管理员")]
        display_name: String,
        /// 数据库连接串,缺省读取 DATABASE_URL 环境变量
        #[arg(long)]
        database_url: Option<String>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "projecty_api=debug,tower_http=info,axum::rejection=trace".into()))
        .with(tracing_subscriber::fmt::layer())
        .init();

    match Cli::parse().command {
        None => serve().await,
        Some(Command::Admin { action }) => admin(action).await,
    }
}

async fn serve() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let db = connect_database(&config.database_url).await.context("failed to connect postgres database")?;
    Migrator::up(&db, None).await.context("failed to apply pending database migrations")?;

    // 确保内置项目模板存在
    if let Err(e) = modules::project_templates::service::ensure_builtin_templates(&db).await {
        tracing::error!(?e, "failed to seed builtin project templates");
    }

    // 内置产品使用手册:正文编在二进制里,这里按需写进知识库(升级时整篇重建)。
    // 库里还没有用户时会跳过,由下面的 `admin create` 那条路补上。
    seed_builtin_manual(&db).await;

    let bind_addr = config.bind_addr()?;
    let listener = TcpListener::bind(bind_addr).await.context("failed to bind api listener")?;

    // Webhook 异步推送 worker（与 HTTP server 共享同一个 DB connection pool）
    tokio::spawn(modules::webhooks::worker::run(db.clone()));

    // 邮件通知投递 worker（docs/19）：邮件 = 站内通知外发，复用站内通知接收人。
    tokio::spawn(modules::email::worker::run(db.clone(), config.web_base_url.clone()));

    // 风险告警扫描 worker（docs/16 §4.1）：A/H 系列 high+ 事件 → 站内通知 + webhook alert.raised
    tokio::spawn(modules::audit::alert_scanner::run(db.clone()));

    // 任务「可以开工」补发 worker：前置已清、开始时间刚到 ⇒ 补发一条 unblocked（agent 排期）。
    // 首次 tick 跳过，避免启动瞬间对存量任务一次涌出一批。
    let db_for_start_due = db.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        interval.tick().await;
        loop {
            interval.tick().await;
            match modules::tasks::service::scan_start_due(&db_for_start_due).await {
                Ok(n) if n > 0 => tracing::info!(count = n, "补发「可以开工」通知"),
                Ok(_) => {}
                Err(error) => tracing::warn!(?error, "任务开工扫描失败"),
            }
        }
    });

    // Wiki 自动快照后台任务（默认 5min 一次,created_by 使用管理员账户）
    let db_for_snap = db.clone();
    tokio::spawn(async move {
        use projecty_entity::{users as users_ent, users::Column};
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
        let admin_id = users_ent::Entity::find()
            .filter(Column::SystemRole.eq("super_admin"))
            .filter(Column::DeletedAt.is_null())
            .one(&db_for_snap)
            .await
            .ok()
            .flatten()
            .map(|u| u.id)
            .unwrap_or_else(Uuid::nil);
        modules::wiki::versions::spawn_auto_snapshot_task(db_for_snap, 300, admin_id);
    });

    // 存储层 GC 后台任务:每小时清理无引用附件(24h 宽限)与过期分片上传会话
    let db_for_gc = db.clone();
    let upload_dir_for_gc = config.upload_dir.clone();
    // 演习模式:默认只写日志不删文件,便于上线首轮核对判据(见 PROJECTY_GC_DRY_RUN)。
    let gc_dry_run = config.gc_dry_run;
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        // interval 首次 tick 立即触发,启动即先跑一轮,清掉停机期间积压的垃圾。
        loop {
            interval.tick().await;
            if let Err(error) = modules::storage::service::gc_storage(&db_for_gc, &upload_dir_for_gc, gc_dry_run).await {
                tracing::warn!(?error, "storage gc task failed");
            }
        }
    });

    tracing::info!(addr = %bind_addr, "Projecty API listening");

    // Kill Switch 内存缓存: 启动时从 system_settings 读一次
    use sea_orm::EntityTrait;
    let kill_switch_active = projecty_entity::system_settings::Entity::find_by_id("singleton")
        .one(&db)
        .await
        .ok()
        .flatten()
        .map(|s| s.kill_switch_active)
        .unwrap_or(false);
    tracing::info!(kill_switch_active, "kill switch initial state");
    let kill_switch = std::sync::Arc::new(tokio::sync::RwLock::new(kill_switch_active));

    // 优雅停机：SIGTERM / Ctrl-C 后停止 accept，等在途请求写完（超过 GRACE 强制退出）。
    // 排空与时限都在 http::shutdown 里，那里有真 TCP 连接的端到端测试。
    http::shutdown::serve_with_shutdown(listener, app::build_router(AppState::new(config, db, kill_switch)), shutdown_signal(), http::shutdown::GRACE)
        .await
        .context("api server failed")?;
    tracing::info!("api server stopped");
    Ok(())
}

/// 等停机信号：Ctrl-C（交互 / 前台）或 SIGTERM（docker stop、systemd、更新边车重建容器）。
async fn shutdown_signal() {
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                // 注册失败不能 panic：那等于「收到更新指令容器直接崩」，比不优雅停机更糟。
                tracing::warn!(?error, "SIGTERM 监听注册失败，只响应 Ctrl-C");
                std::future::pending::<()>().await;
            }
        }
    };
    // Windows 没有 SIGTERM 语义，只监听 Ctrl-C。
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    tokio::select! {
        _ = interrupt => tracing::info!("收到停机信号（Ctrl-C）"),
        _ = terminate => tracing::info!("收到停机信号（SIGTERM）"),
    }
    tracing::info!(grace_seconds = http::shutdown::GRACE.as_secs(), "停止接受新请求，等待在途请求完成");
}

async fn admin(action: AdminAction) -> anyhow::Result<()> {
    let AdminAction::Create {
        account,
        password,
        display_name,
        database_url,
    } = action;
    let database_url = database_url
        .or_else(|| std::env::var("DATABASE_URL").ok())
        .context("需要通过 --database-url 或 DATABASE_URL 提供数据库连接串")?;
    let db = connect_database(&database_url).await.context("failed to connect postgres database")?;
    Migrator::up(&db, None).await.context("failed to apply pending database migrations")?;

    let user = modules::users::service::create_user(
        &db,
        None,
        modules::users::service::NewUser {
            account,
            password,
            display_name,
            system_role: domain::permissions::SystemRole::SuperAdmin,
            user_type: "human".to_owned(),
            department_ids: vec![],
        },
    )
    .await
    .map_err(|error| anyhow::anyhow!("创建超级管理员失败:{error}"))?;
    println!("超级管理员已创建:账号 {},显示名 {}", user.account, user.display_name);

    // 内置手册的播种挂在这里是有原因的:全新离线安装的顺序是「先起容器、install.sh
    // 之后才 admin create」(deploy/install.sh),而 `wikis.created_by` 是
    // `REFERENCES users(id)` 硬外键 —— 启动那一刻库里一个用户都没有,插不进去。
    // 所以第一次启动会跳过,由这里在第一个用户落地后补上(见 wiki/manual.rs 文件头第 4 条)。
    seed_builtin_manual(&db).await;
    Ok(())
}

/// 播种内置手册并打日志。
///
/// **失败不拦启动**:手册是内容不是功能,为它让服务起不来(用户装完打不开)
/// 比手册缺一篇严重得多。真正需要排查时看这行 error 日志。
async fn seed_builtin_manual(db: &sea_orm::DatabaseConnection) {
    match modules::wiki::manual::ensure_builtin_manual(db).await {
        Ok(0) => {}
        Ok(pages) => tracing::info!(pages, "builtin manual seeded"),
        Err(error) => tracing::error!(?error, "failed to seed builtin manual"),
    }
}
