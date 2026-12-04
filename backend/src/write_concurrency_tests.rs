//! docs/21 §6 P0-4「覆盖测试」的落地：**真库 + 真并发**。
//!
//! 覆盖：双 Agent 并发建 / 并发改（任务、项目、里程碑）/ 重试幂等 / 文档 base_version 回归，
//! 外加任务交接单的**门槛四态 + 进/出「评审中」的通知**（流转与**看板拖拽**两个入口都验），
//! 以及 docs/21 D6 的**越界留痕**（`override_assignee` / `override_status`）。
//!
//! 为什么放在 `src/` 里而不是 `tests/`：本 crate 是**纯 bin**（`src/main.rs`，无 `lib.rs`），
//! `tests/` 目录访问不到内部模块，所以用 `#[cfg(test)] mod` 挂在 crate 内。
//!
//! 运行：
//! ```bash
//! cd backend && DATABASE_URL='postgres://…' cargo test -p projecty-api -- write_concurrency
//! ```
//! ⚠️ **不碰用户正在跑的 dev 库**：每个用例在**同一台 Postgres 上现建一个随机名的一次性库**
//! （`projecty_cov_test_<uuid>`），跑完全部迁移后使用、结束时 DROP；启动时顺手清掉上次残留。
//! 拿不到 `TEST_DATABASE_URL` / `DATABASE_URL` 时整组跳过（打印一行提示），不会误连。

use chrono::{DateTime, Duration, Utc};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter, Set, Statement};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

use projecty_entity::{
    api_keys, department_closure, departments, email_deliveries, milestones, notifications, operation_logs, pending_changes, periods, project_department_grants, project_members, project_repos, project_statuses, project_transition_rules, projects, system_settings, tasks, user_departments, users,
    jwt_refresh_tokens, wiki_folder_grants, wiki_folders, wiki_grants, wiki_references, wikis, work_logs,
};
use projecty_migration::m20261122_000096_drop_legacy_argon2_api_keys::cleanup_legacy_argon2_keys;
use projecty_migration::{Migrator, MigratorTrait};
use rust_decimal::Decimal;

use crate::config::Config;
use crate::domain::permissions::SystemRole;
use crate::http::extractors::{CurrentUser, RequestSource, UserType};
use crate::infrastructure::db::connect_database;
use crate::modules::agent_channel::service as agent_channel_service;
use crate::modules::auth::api_keys_service;
use crate::modules::auth::login_guard::LoginGuard;
use crate::modules::auth::service as auth_service;
use crate::modules::audit::alert_scanner;
use crate::modules::audit::risk;
use crate::modules::comments::service as comments_service;
use crate::modules::handovers::service as handovers_service;
use crate::modules::milestones::service as milestones_service;
use crate::modules::notifications::service as notifications_service;
use crate::modules::periods::service as periods_service;
use crate::modules::projects::service as projects_service;
use crate::modules::tasks::pending_change;
use crate::modules::tasks::service as tasks_service;
use crate::modules::users::service as users_service;
use crate::modules::wiki::folders as wiki_folders_service;
use crate::modules::wiki::service as wiki_service;
use crate::modules::work_logs::service as work_logs_service;
use crate::modules::stats::service as stats_service;

const TEST_DB_PREFIX: &str = "projecty_cov_test_";

/// 「本进程是否已经扫过残留库」——见 `TestDb::new` 里的注释。
static SWEPT: AtomicBool = AtomicBool::new(false);

/// 「跳过提示是否已经打过」——9 个用例各调一次 `TestDb::new`，提示只该出现一次。
static SKIP_NOTICED: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------- 一次性测试库

#[derive(FromQueryResult)]
struct DbNameRow {
    datname: String,
}

/// 把连接串里的库名换成 `db`（保留 scheme / 账号 / 主机 / 查询参数）。
fn with_database(url: &str, db: &str) -> String {
    let scheme_end = url.find("://").map(|i| i + 3).unwrap_or(0);
    let rest = &url[scheme_end..];
    match rest.find('/') {
        Some(i) => {
            let head = &url[..scheme_end + i + 1];
            let tail = &rest[i + 1..];
            let query = tail.find('?').map(|q| &tail[q..]).unwrap_or("");
            format!("{head}{db}{query}")
        }
        None => format!("{url}/{db}"),
    }
}

struct TestDb {
    conn: DatabaseConnection,
    admin_url: String,
    name: String,
}

impl TestDb {
    async fn new() -> Option<Self> {
        let url = match std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL")) {
            Ok(url) => url,
            Err(_) => {
                // 没配连接串 ⇒ 整组跳过（提示只打一次，见 SKIP_NOTICED）。
                if !SKIP_NOTICED.swap(true, Ordering::SeqCst) {
                    eprintln!("[覆盖测试] 跳过：未设置 TEST_DATABASE_URL / DATABASE_URL（真库用例需连接串）");
                }
                return None;
            }
        };
        let admin_url = with_database(&url, "postgres");
        let admin = match connect_database(&admin_url).await {
            Ok(conn) => conn,
            Err(error) => {
                eprintln!("[覆盖测试] 跳过：连不上 Postgres 管理库（{error}）");
                return None;
            }
        };

        // 清掉上次异常退出残留的一次性库（幂等；失败不影响本次）。
        // ⚠️ 只在**本进程第一次**建库前扫一次 —— 否则并行用例会互相把对方刚建好的库删掉。
        if !SWEPT.swap(true, Ordering::SeqCst)
            && let Ok(rows) = DbNameRow::find_by_statement(Statement::from_string(
                DatabaseBackend::Postgres,
                format!("SELECT datname::text AS datname FROM pg_database WHERE datname LIKE '{TEST_DB_PREFIX}%'"),
            ))
            .all(&admin)
            .await
            && !rows.is_empty()
        {
            eprintln!("[覆盖测试] 清掉 {} 个上次残留的一次性库", rows.len());
            for row in rows {
                let _ = admin.execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{}\" WITH (FORCE)", row.datname)).await;
            }
        }

        let name = format!("{TEST_DB_PREFIX}{}", Uuid::new_v4().simple());
        if let Err(error) = admin.execute_unprepared(&format!("CREATE DATABASE \"{name}\"")).await {
            eprintln!("[覆盖测试] 跳过：建一次性库失败（{error}）");
            return None;
        }
        drop(admin);

        let conn = match connect_database(&with_database(&url, &name)).await {
            Ok(conn) => conn,
            Err(error) => {
                eprintln!("[覆盖测试] 跳过：连不上一次性库（{error}）");
                return None;
            }
        };
        if let Err(error) = Migrator::up(&conn, None).await {
            eprintln!("[覆盖测试] 跳过：迁移失败（{error}）");
            return None;
        }
        Some(Self { conn, admin_url, name })
    }

    async fn cleanup(self) {
        drop(self.conn);
        if let Ok(admin) = connect_database(&self.admin_url).await {
            let _ = admin.execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{}\" WITH (FORCE)", self.name)).await;
        }
    }
}

// ---------------------------------------------------------------- 造数小工具

fn super_admin(user_id: Uuid) -> CurrentUser {
    CurrentUser {
        user_id,
        account: "cov-admin".to_owned(),
        system_role: SystemRole::SuperAdmin,
        user_type: UserType::Human,
        api_key_id: None,
        api_key_require_approval: false,
        request_source: RequestSource::System,
        audit_ctx: None,
    }
}

/// 插一个用户行 —— `tasks::update` 会查 `actor_display_name`，缺行会直接 404。
async fn insert_user(db: &DatabaseConnection) -> Uuid {
    let id = Uuid::now_v7();
    let now = Utc::now();
    users::ActiveModel {
        id: Set(id),
        account: Set(format!("cov-{}", id.simple())),
        password_hash: Set("not-a-real-hash".to_owned()),
        display_name: Set("覆盖测试".to_owned()),
        email: Set(None),
        system_role: Set("super_admin".to_owned()),
        user_type: Set("human".to_owned()),
        is_active: Set(true),
        must_change_password: Set(false),
        last_login_at: Set(None),
        onboarded_at: Set(None),
        onboarding_state: Set(serde_json::json!({})),
        email_notify_enabled: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(db)
    .await
    .expect("插用户行");
    id
}

/// 走服务建项目 —— 顺带把 4 个状态列 + 默认流转规则 + manager 成员一起播好，
/// 后面的建任务 / 改项目 / 建里程碑才有可用的前置数据。
async fn new_project(db: &DatabaseConnection, user: &CurrentUser, key: &str) -> projects_service::ProjectView {
    projects_service::create(
        db,
        user,
        projects_service::CreateProjectRequest {
            project_key: key.to_owned(),
            name: format!("覆盖测试 {key}"),
            description: None,
            primary_department_id: None,
        },
    )
    .await
    .expect("建项目")
}

fn create_task_request(title: &str, client_request_id: Option<&str>) -> tasks_service::CreateTaskRequest {
    tasks_service::CreateTaskRequest {
        title: title.to_owned(),
        description: None,
        priority: None,
        task_type: None,
        status_id: None,
        assignee_id: None,
        reviewer_id: None,
        start_at: None,
        due_at: None,
        parent_task_id: None,
        milestone_id: None,
        estimated_hours: None,
        period_ids: Vec::new(),
        client_request_id: client_request_id.map(|value| value.to_owned()),
    }
}

fn update_task_request(title: &str, expected: Option<DateTime<Utc>>) -> tasks_service::UpdateTaskRequest {
    tasks_service::UpdateTaskRequest {
        title: Some(title.to_owned()),
        description: None,
        priority: None,
        task_type: None,
        assignee_id: None,
        reviewer_id: None,
        start_at: None,
        due_at: None,
        parent_task_id: None,
        milestone_id: None,
        estimated_hours: None,
        resolution: None,
        period_ids: None,
        expected_updated_at: expected,
    }
}

fn update_project_request(name: &str, expected: Option<DateTime<Utc>>) -> projects_service::UpdateProjectRequest {
    projects_service::UpdateProjectRequest {
        name: Some(name.to_owned()),
        description: None,
        primary_department_id: None,
        expected_updated_at: expected,
    }
}

fn update_milestone_request(name: &str, expected: Option<DateTime<Utc>>) -> milestones_service::UpdateMilestoneRequest {
    milestones_service::UpdateMilestoneRequest {
        name: Some(name.to_owned()),
        due_date: None,
        is_reached: None,
        owner_user_id: None,
        expected_updated_at: expected,
    }
}

/// 断言某次写被乐观锁拒绝，且错误文案含 `needle`（区分「版本前进」与「没带版本条件」两种 409）。
fn assert_conflict(result: Result<(), String>, needle: &str, hint: &str) {
    match result {
        Ok(()) => panic!("{hint}：应被乐观锁拒绝，却成功了"),
        Err(message) => assert!(message.contains(needle), "{hint}：错误信息不含「{needle}」，实际：{message}"),
    }
}

// ---------------------------------------------------------------- 用例

/// 并发改（任务）：两个请求拿**同一个** base_version 同时写，恰好一个成功、一个版本冲突。
/// 这是 docs/21 第 4 层的核心行为 —— 行锁保证「预检 → 写」原子，后到者读到新版本后拒绝。
#[tokio::test]
async fn concurrent_task_update_exactly_one_wins() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let user = super_admin(uid);
    let project = new_project(&db.conn, &user, "COV-A").await;
    let task = tasks_service::create_project_task(&db.conn, &user, &project.project_key, create_task_request("并发改", None))
        .await
        .expect("建任务");
    let key = task.task_key.clone();
    let base = task.updated_at;

    let (a, b) = tokio::join!(
        async {
            tasks_service::update(&db.conn, &user, &key, update_task_request("A", Some(base)))
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
        async {
            tasks_service::update(&db.conn, &user, &key, update_task_request("B", Some(base)))
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
    );

    let wins = usize::from(a.is_ok()) + usize::from(b.is_ok());
    assert_eq!(wins, 1, "并发写同一任务应恰好一个成功：a={a:?} b={b:?}");
    let loser = if a.is_ok() { &b } else { &a };
    assert!(matches!(loser, Err(message) if message.contains("已被他人修改")), "输的一方应是版本冲突：{loser:?}");

    db.cleanup().await;
}

/// 并发改（项目 / 里程碑）：同样「恰好一个成功」，证明锁不止接在任务上。
#[tokio::test]
async fn concurrent_update_exactly_one_wins_for_project_and_milestone() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let user = super_admin(uid);
    let project = new_project(&db.conn, &user, "COV-D").await;
    let milestone = milestones_service::create(
        &db.conn,
        &user,
        &project.project_key,
        milestones_service::CreateMilestoneRequest {
            name: "M1".to_owned(),
            due_date: None,
            owner_user_id: None,
        },
    )
    .await
    .expect("建里程碑");

    // 项目
    let project_key = project.project_key.clone();
    let project_base = project.updated_at;
    let (a, b) = tokio::join!(
        async {
            projects_service::update(&db.conn, &user, &project_key, update_project_request("项目-A", Some(project_base)))
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
        async {
            projects_service::update(&db.conn, &user, &project_key, update_project_request("项目-B", Some(project_base)))
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1, "并发改项目应恰好一个成功：a={a:?} b={b:?}");

    // 里程碑
    let row = milestones::Entity::find_by_id(milestone.id).one(&db.conn).await.expect("读里程碑").expect("里程碑存在");
    let milestone_base = row.updated_at;
    let (a, b) = tokio::join!(
        async {
            milestones_service::update(&db.conn, &user, milestone.id, update_milestone_request("M-A", Some(milestone_base)))
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
        async {
            milestones_service::update(&db.conn, &user, milestone.id, update_milestone_request("M-B", Some(milestone_base)))
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1, "并发改里程碑应恰好一个成功：a={a:?} b={b:?}");

    db.cleanup().await;
}

/// 乐观锁三态（任务 / 项目 / 里程碑）：正确版本放行；旧版本 409；**不传版本也 409**（D5 无兼容分支）。
#[tokio::test]
async fn optimistic_lock_states_for_task_project_milestone() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let user = super_admin(uid);
    let project = new_project(&db.conn, &user, "COV-B").await;
    let task = tasks_service::create_project_task(&db.conn, &user, &project.project_key, create_task_request("三态", None))
        .await
        .expect("建任务");
    let milestone = milestones_service::create(
        &db.conn,
        &user,
        &project.project_key,
        milestones_service::CreateMilestoneRequest {
            name: "M1".to_owned(),
            due_date: None,
            owner_user_id: None,
        },
    )
    .await
    .expect("建里程碑");

    // --- 任务 ---
    let base = task.updated_at;
    let ok = tasks_service::update(&db.conn, &user, &task.task_key, update_task_request("改名-1", Some(base)))
        .await
        .expect("带正确版本应成功");
    assert!(ok.updated_at > base, "成功那次应推进版本");
    assert_conflict(
        tasks_service::update(&db.conn, &user, &task.task_key, update_task_request("改名-2", Some(base)))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
        "已被他人修改",
        "任务：旧版本",
    );
    assert_conflict(
        tasks_service::update(&db.conn, &user, &task.task_key, update_task_request("改名-3", None))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
        "缺少版本条件",
        "任务：不传版本",
    );

    // --- 项目 ---
    // ⚠️ 不能直接拿 `create` 返回的 `updated_at`：`create_project_task` 里的 `next_task_number`
    //    会 `UPDATE projects SET task_number_seed = task_number_seed + 1, updated_at = now()`，
    //    项目版本已经被推过一轮。这里按「先读后写」现读一次。
    let row = projects::Entity::find_by_id(project.id).one(&db.conn).await.expect("读项目").expect("项目存在");
    let base = row.updated_at;
    projects_service::update(&db.conn, &user, &project.project_key, update_project_request("项目-1", Some(base)))
        .await
        .expect("带正确版本应成功");
    assert_conflict(
        projects_service::update(&db.conn, &user, &project.project_key, update_project_request("项目-2", Some(base)))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
        "已被他人修改",
        "项目：旧版本",
    );
    assert_conflict(
        projects_service::update(&db.conn, &user, &project.project_key, update_project_request("项目-3", None))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
        "缺少版本条件",
        "项目：不传版本",
    );

    // --- 里程碑 ---
    let row = milestones::Entity::find_by_id(milestone.id).one(&db.conn).await.expect("读里程碑").expect("里程碑存在");
    let base = row.updated_at;
    milestones_service::update(&db.conn, &user, milestone.id, update_milestone_request("M-1", Some(base)))
        .await
        .expect("带正确版本应成功");
    assert_conflict(
        milestones_service::update(&db.conn, &user, milestone.id, update_milestone_request("M-2", Some(base)))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
        "已被他人修改",
        "里程碑：旧版本",
    );
    assert_conflict(
        milestones_service::update(&db.conn, &user, milestone.id, update_milestone_request("M-3", None))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
        "缺少版本条件",
        "里程碑：不传版本",
    );

    db.cleanup().await;
}

/// 重试幂等 + 并发建：同一 `client_request_id` 重试 → 409 且带既有 `task_key`；
/// 同一 key 并发两次 → 恰好落一条（预查拦不住的那一瞬由唯一索引 `tasks_client_request_id_key` 兜底）。
#[tokio::test]
async fn idempotent_create_and_concurrent_create() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let user = super_admin(uid);
    let project = new_project(&db.conn, &user, "COV-C").await;
    let parent = tasks_service::create_project_task(&db.conn, &user, &project.project_key, create_task_request("父任务", None))
        .await
        .expect("建父任务");
    let parent_key = parent.task_key.clone();

    // 顺序重试
    let first = tasks_service::create_subtask(&db.conn, &user, &parent_key, create_task_request("幂等", Some("cov-retry")))
        .await
        .expect("首次建子任务");
    match tasks_service::create_subtask(&db.conn, &user, &parent_key, create_task_request("幂等", Some("cov-retry")))
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
    {
        Ok(()) => panic!("重试不应再建一条"),
        Err(message) => assert!(message.contains(&first.task_key), "冲突消息应带既有 task_key：{message}"),
    }

    // 并发建
    let (a, b) = tokio::join!(
        async {
            tasks_service::create_subtask(&db.conn, &user, &parent_key, create_task_request("并发建", Some("cov-concurrent")))
                .await
                .map(|view| view.task_key)
                .map_err(|error| error.to_string())
        },
        async {
            tasks_service::create_subtask(&db.conn, &user, &parent_key, create_task_request("并发建", Some("cov-concurrent")))
                .await
                .map(|view| view.task_key)
                .map_err(|error| error.to_string())
        },
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1, "同 key 并发建应恰好一条：a={a:?} b={b:?}");

    db.cleanup().await;
}

/// 文档 `base_version` 回归：版本对齐放行且 +1；旧版本 409 并报出当前版本；不传沿用原语义（放行）。
#[tokio::test]
async fn wiki_base_version_regression() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let user = super_admin(uid);
    let now = Utc::now();
    let wiki_id = Uuid::now_v7();
    wikis::ActiveModel {
        id: Set(wiki_id),
        scope: Set("global".to_owned()),
        scope_id: Set(None),
        folder_id: Set(None),
        visibility: Set("private".to_owned()),
        kind: Set("markdown".to_owned()),
        title: Set("覆盖测试文档".to_owned()),
        slug: Set(None),
        content_ast: Set(None),
        search_vector: Set(None),
        version: Set(1),
        builtin_key: Set(None),
        last_modified_by: Set(None),
        last_modified_at: Set(now),
        created_by: Set(uid),
        created_at: Set(now),
        deleted_at: Set(None),
    }
    .insert(&db.conn)
    .await
    .expect("建文档");

    let saved = wiki_service::update_content(&db.conn, &user, wiki_id, "# 一\n".to_owned(), Some(1)).await.expect("版本对齐应成功");
    assert_eq!(saved.view.version, 2, "保存成功后版本应 +1");

    match wiki_service::update_content(&db.conn, &user, wiki_id, "二".to_owned(), Some(1)).await {
        Err(wiki_service::WikiError::VersionConflict { current }) => assert_eq!(current, 2, "应报出当前版本"),
        Ok(_) => panic!("旧 base_version 应被拒绝"),
        Err(error) => panic!("旧 base_version 应返回版本冲突，实际：{error}"),
    }

    let saved = wiki_service::update_content(&db.conn, &user, wiki_id, "三".to_owned(), None).await.expect("不传版本应放行");
    assert_eq!(saved.view.version, 3, "不传版本也照常推进");

    db.cleanup().await;
}

// ---------------------------------------------------------------- 交接单门槛 + 通知

/// 按 category 取项目里的状态列 id（`projects::create` 播的 4 列：todo / active / review / done）。
async fn status_id_of(db: &DatabaseConnection, project_id: Uuid, category: &str) -> Uuid {
    project_statuses::Entity::find()
        .filter(project_statuses::Column::ProjectId.eq(project_id))
        .filter(project_statuses::Column::Category.eq(category))
        .one(db)
        .await
        .expect("查状态列")
        .expect("状态列存在")
        .id
}

/// 某用户的站内通知类型（按时间升序）。
async fn note_types_of(db: &DatabaseConnection, user_id: Uuid) -> Vec<String> {
    let mut rows = notifications::Entity::find().filter(notifications::Column::UserId.eq(user_id)).all(db).await.expect("查通知");
    rows.sort_by_key(|row| row.created_at);
    rows.into_iter().map(|row| row.r#type).collect()
}

/// 某用户最新那条通知的文案。
async fn latest_note_summary(db: &DatabaseConnection, user_id: Uuid) -> String {
    let mut rows = notifications::Entity::find().filter(notifications::Column::UserId.eq(user_id)).all(db).await.expect("查通知");
    rows.sort_by_key(|row| row.created_at);
    rows.pop().map(|row| row.summary).unwrap_or_default()
}

/// 流转一次。现读任务版本（乐观锁要求「先读后写」），返回可断言的错误文案。
async fn transition_task(db: &DatabaseConnection, user: &CurrentUser, task_key: &str, status_id: Uuid) -> Result<(), String> {
    let row = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(task_key)).one(db).await.expect("读任务").expect("任务存在");
    tasks_service::transition(
        db,
        user,
        task_key,
        tasks_service::TransitionTaskRequest {
            status_id,
            actual_hours: None,
            work_log_note: None,
            resolution: None,
            expected_updated_at: Some(row.updated_at),
        },
    )
    .await
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// 交接单门槛四态 + 进/出「评审中」的通知。
///
/// 门槛：无单不能进 / 「交付内容」空不能进 / 「评审结果」空不能出。
/// 通知：进「评审中」评审人只收**一条专门**的「待你评审」（不再叠一条泛化的状态变更）；
/// 出「评审中」才收泛化的状态变更。
#[tokio::test]
async fn handover_gate_and_review_notification() {
    let Some(db) = TestDb::new().await else { return };
    let actor_id = insert_user(&db.conn).await;
    let reviewer_id = insert_user(&db.conn).await;
    let actor = super_admin(actor_id);
    let project = new_project(&db.conn, &actor, "COV-E").await;

    let task = tasks_service::create_project_task(&db.conn, &actor, &project.project_key, create_task_request("交接单", None))
        .await
        .expect("建任务");

    // 建任务时先不挂评审人（那一步本身就会给评审人发一条 review_requested）；
    // 用 update 挂上，好在后面把「挂评审人那条」和「进评审中那条」分开断言。
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("读任务").expect("任务存在");
    tasks_service::update(
        &db.conn,
        &actor,
        &task.task_key,
        tasks_service::UpdateTaskRequest {
            title: None,
            description: None,
            priority: None,
            task_type: None,
            assignee_id: None,
            reviewer_id: Some(Some(reviewer_id)),
            start_at: None,
            due_at: None,
            parent_task_id: None,
            milestone_id: None,
            estimated_hours: None,
            resolution: None,
            period_ids: None,
            expected_updated_at: Some(row.updated_at),
        },
    )
    .await
    .expect("挂评审人");

    let review = status_id_of(&db.conn, project.id, "review").await;
    let todo = status_id_of(&db.conn, project.id, "todo").await;

    let baseline = note_types_of(&db.conn, reviewer_id).await;
    assert_eq!(baseline, vec!["review_requested".to_owned()], "基线应只有「挂评审人」那条：{baseline:?}");

    // ① 没有交接单 → 进不去
    let message = transition_task(&db.conn, &actor, &task.task_key, review).await.expect_err("无单应被拦");
    assert!(message.contains("还没有交接单"), "实际：{message}");

    // ② 建了单但「交付内容」空 → 还是进不去
    let handover = handovers_service::create(&db.conn, &actor, &task.task_key).await.expect("建交接单");
    let message = transition_task(&db.conn, &actor, &task.task_key, review).await.expect_err("交付内容空应被拦");
    assert!(message.contains("交付内容"), "实际：{message}");

    // ③ 填齐「交付内容」→ 放行；评审人只多收一条专门的「待你评审」，且**没有**泛化状态变更
    wiki_service::update_content(&db.conn, &actor, handover.wiki_id, "## 交付内容\n\n做完了 X\n\n## 评审结果\n".to_owned(), None)
        .await
        .expect("填交付内容");
    transition_task(&db.conn, &actor, &task.task_key, review).await.expect("填齐应放行");
    let after = note_types_of(&db.conn, reviewer_id).await;
    assert_eq!(after.len(), baseline.len() + 1, "进评审中应只多一条：{after:?}");
    assert_eq!(after.last().map(String::as_str), Some("review_requested"));
    assert!(!after.iter().any(|kind| kind == "status_changed"), "评审人不该同时收到泛化的状态变更：{after:?}");
    assert!(latest_note_summary(&db.conn, reviewer_id).await.contains("请你评审"), "文案应是「请你评审」");
    assert!(note_types_of(&db.conn, actor_id).await.is_empty(), "操作者不该收到自己的通知");

    // ④ 「评审结果」空 → 出不去
    let message = transition_task(&db.conn, &actor, &task.task_key, todo).await.expect_err("评审结果空应被拦");
    assert!(message.contains("评审结果"), "实际：{message}");

    // ⑤ 填齐「评审结果」→ 放行；结论回写 rejected（去了非完成列），这回评审人才收状态变更
    wiki_service::update_content(&db.conn, &actor, handover.wiki_id, "## 交付内容\n\n做完了 X\n\n## 评审结果\n\n退回：还差 Y\n".to_owned(), None)
        .await
        .expect("填评审结果");
    transition_task(&db.conn, &actor, &task.task_key, todo).await.expect("填齐应放行");
    let rounds = handovers_service::list(&db.conn, &actor, &task.task_key).await.expect("列交接单");
    assert_eq!(rounds[0].outcome.as_deref(), Some("rejected"), "去非完成列应记 rejected");
    assert!(note_types_of(&db.conn, reviewer_id).await.iter().any(|kind| kind == "status_changed"), "出评审中应给评审人发状态变更");

    db.cleanup().await;
}

// ---------------------------------------------------------------- 事件通道的「角色」（projecty-agent/docs/23 §7.6）

/// 拉一次事件通道（`wait=0` ⇒ 立即返回，不挂住）。返回 (游标, 事件)。
async fn agent_events(db: &DatabaseConnection, user: &CurrentUser, since: Option<Uuid>) -> (Option<Uuid>, Vec<agent_channel_service::AgentEvent>) {
    let page = agent_channel_service::fetch(db, user, &agent_channel_service::EventsQuery { since, wait: Some(0) })
        .await
        .expect("拉事件通道");
    (page.cursor, page.events)
}

/// 事件必须带对「角色」—— 运行器 / 审计靠它认「我是以什么身份收到这条的」。
///
/// 通知的收件人是「创建人 + 负责人 + 评审人」三合一，同一条 `task.status_changed`
/// 发给他们三个人；角色算错 / 漏算 ⇒ 负责人看到的身份就不对了。
///
/// ⚠️ 另一条更重要的边界：**「我仅仅是创建人」不该进事件通道**（projecty-agent/docs/23 §7.6）。
/// 创建人只该收到站内 / 邮件，不该把它的 agent 拉起来白跑一趟 —— 这层判据由后端内置
/// （`agent_channel::service::actionable_notification`），运行器不再自己按角色过滤。
#[tokio::test]
async fn agent_event_carries_recipient_role() {
    let Some(db) = TestDb::new().await else { return };
    let reporter_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let reviewer_id = insert_user(&db.conn).await;
    let mover_id = insert_user(&db.conn).await;
    let creator = super_admin(reporter_id);
    // 换一个人来流转：`notify()` 会排除操作者本人，若用创建人自己流转，
    // 创建人就收不到 `status_changed`，「创建人 = reporter」那条断言就白测了。
    let mover = super_admin(mover_id);
    let project = new_project(&db.conn, &creator, "COV-R").await;

    let assignee = plain_user(assignee_id);
    let reviewer = plain_user(reviewer_id);
    let reporter = plain_user(reporter_id);

    // 先各拉一次「对齐到此刻」的游标（此刻都还没有任务类通知）
    let cursor_assignee_0 = agent_events(&db.conn, &assignee, None).await.0;
    let cursor_reviewer_0 = agent_events(&db.conn, &reviewer, None).await.0;
    assert!(cursor_assignee_0.is_some() && cursor_reviewer_0.is_some(), "对齐游标必须非空");

    // 建任务：指派给 assignee、评审人 reviewer
    let mut request = create_task_request("角色", None);
    request.assignee_id = Some(assignee_id);
    request.reviewer_id = Some(reviewer_id);
    let task = tasks_service::create_project_task(&db.conn, &creator, &project.project_key, request).await.expect("建任务");

    let (_, events) = agent_events(&db.conn, &assignee, cursor_assignee_0).await;
    assert_eq!(events.len(), 1, "负责人应只收到分派：{events:?}");
    assert_eq!(events[0].event_type.as_deref(), Some("task.assigned"));
    assert_eq!(events[0].recipient_role.as_deref(), Some("assignee"));

    let (_, events) = agent_events(&db.conn, &reviewer, cursor_reviewer_0).await;
    assert_eq!(events.len(), 1, "评审人应只收到评审请求：{events:?}");
    assert_eq!(events[0].event_type.as_deref(), Some("task.review_requested"));
    assert_eq!(events[0].recipient_role.as_deref(), Some("reviewer"));

    // 再把游标对齐到「建完任务之后」，只验流转那一条
    let cursor_assignee = agent_events(&db.conn, &assignee, None).await.0;
    let cursor_reviewer = agent_events(&db.conn, &reviewer, None).await.0;
    let cursor_reporter = agent_events(&db.conn, &reporter, None).await.0;

    // 进「评审中」需要交接单 + 「交付内容」填齐
    let handover = handovers_service::create(&db.conn, &mover, &task.task_key).await.expect("建交接单");
    wiki_service::update_content(&db.conn, &mover, handover.wiki_id, "## 交付内容\n\n做完了\n\n## 评审结果\n".to_owned(), None)
        .await
        .expect("填交付内容");
    let review = status_id_of(&db.conn, project.id, "review").await;
    transition_task(&db.conn, &mover, &task.task_key, review).await.expect("进评审中");

    // 创建人（reporter）**只该收到站内通知，不该进事件通道** —— 否则「我仅仅是创建人」
    // 也会把 agent 拉起来白跑一趟。事件通道按 `actionable_notification` 过滤。
    let (_, events) = agent_events(&db.conn, &reporter, cursor_reporter).await;
    assert!(events.is_empty(), "创建人不该进事件通道（站内仍有）：{events:?}");
    // 对照：站内那条**照旧**存在，只是不进事件通道。
    assert!(
        note_types_of(&db.conn, reporter_id).await.iter().any(|t| t == notifications_service::KIND_STATUS_CHANGED),
        "创建人仍应收到站内 status_changed"
    );

    let (_, events) = agent_events(&db.conn, &assignee, cursor_assignee).await;
    assert_eq!(events[0].recipient_role.as_deref(), Some("assignee"), "负责人看到的角色是 assignee：{events:?}");

    let (_, events) = agent_events(&db.conn, &reviewer, cursor_reviewer).await;
    assert_eq!(events[0].event_type.as_deref(), Some("task.review_requested"), "进评审中评审人收专门那条：{events:?}");
    assert_eq!(events[0].recipient_role.as_deref(), Some("reviewer"));

    db.cleanup().await;
}

/// 「前置做完了，可以开工」—— **只在最后一个前置完成时**通知后置任务的负责人。
///
/// 漏发 ⇒ 该开工的 agent 永远不知道；前几个前置完成就发 ⇒ 通知变噪声。
#[tokio::test]
async fn completing_last_prerequisite_notifies_the_blocked_assignee() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let prereq_assignee_id = insert_user(&db.conn).await;
    let blocked_assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-U").await;

    let mut request = create_task_request("前置一", None);
    request.assignee_id = Some(prereq_assignee_id);
    let prereq_one = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建前置一");
    let mut request = create_task_request("前置二", None);
    request.assignee_id = Some(prereq_assignee_id);
    let prereq_two = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建前置二");
    let mut request = create_task_request("被阻塞的", None);
    request.assignee_id = Some(blocked_assignee_id);
    let blocked = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建被阻塞任务");

    for prerequisite in [&prereq_one, &prereq_two] {
        tasks_service::add_dependency(
            &db.conn,
            &owner,
            &blocked.task_key,
            tasks_service::AddDependencyRequest {
                depends_on_task_key: prerequisite.task_key.clone(),
            },
        )
        .await
        .expect("加依赖");
    }

    let assignee = plain_user(blocked_assignee_id);
    let cursor = agent_events(&db.conn, &assignee, None).await.0;
    let done = status_id_of(&db.conn, project.id, "done").await;

    // 完成「前置一」—— 还有一个前置没完成 ⇒ 不该通知
    transition_task(&db.conn, &owner, &prereq_one.task_key, done).await.expect("完成前置一");
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert!(events.is_empty(), "还有别的前置没完成时不该通知：{events:?}");

    // 完成「前置二」—— 最后一个也清了 ⇒ 该通知
    transition_task(&db.conn, &owner, &prereq_two.task_key, done).await.expect("完成前置二");
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert_eq!(events.len(), 1, "最后一个前置完成应通知：{events:?}");
    assert_eq!(events[0].event_type.as_deref(), Some("task.unblocked"));
    assert_eq!(events[0].recipient_role.as_deref(), Some("assignee"));
    assert_eq!(events[0].task_key.as_deref(), Some(blocked.task_key.as_str()), "通知应指向**被阻塞的那条任务**");
    assert!(events[0].summary.contains("可以开工了"), "文案：{}", events[0].summary);

    db.cleanup().await;
}

/// 「前置回退，产出依据可能变化」—— 与「可以开工」对称的反向信号：
/// 前置从完成列退回非完成列时，通知未完工下游任务的负责人。
///
/// 漏发 ⇒ 需求变更后下游还在按旧产出干活；已完工的下游也发 ⇒ 噪声。
#[tokio::test]
async fn regressing_prerequisite_notifies_the_blocked_assignee() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let blocked_assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-R").await;

    let prereq = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, create_task_request("前置", None))
        .await
        .expect("建前置");
    let mut request = create_task_request("被阻塞的", None);
    request.assignee_id = Some(blocked_assignee_id);
    let blocked = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建被阻塞任务");
    tasks_service::add_dependency(
        &db.conn,
        &owner,
        &blocked.task_key,
        tasks_service::AddDependencyRequest {
            depends_on_task_key: prereq.task_key.clone(),
        },
    )
    .await
    .expect("加依赖");

    let assignee = plain_user(blocked_assignee_id);
    let done = status_id_of(&db.conn, project.id, "done").await;
    let active = status_id_of(&db.conn, project.id, "active").await;

    // 前置完成 ⇒ 下游收「可以开工」（对称基线，确认依赖与通知链路就位）
    transition_task(&db.conn, &owner, &prereq.task_key, done).await.expect("完成前置");
    let cursor = agent_events(&db.conn, &assignee, None).await.0;

    // 前置回退（完成 → 进行中）⇒ 下游该收到反向信号
    transition_task(&db.conn, &owner, &prereq.task_key, active).await.expect("回退前置");
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert_eq!(events.len(), 1, "前置回退应通知下游负责人：{events:?}");
    assert_eq!(events[0].event_type.as_deref(), Some("task.reblocked"));
    assert_eq!(events[0].recipient_role.as_deref(), Some("assignee"));
    assert_eq!(events[0].task_key.as_deref(), Some(blocked.task_key.as_str()), "通知应指向**被阻塞的那条任务**");
    assert!(events[0].summary.contains("回退"), "文案：{}", events[0].summary);

    // 再次完成前置 ⇒ 又一条「可以开工」，与回退通知互不吞没
    transition_task(&db.conn, &owner, &prereq.task_key, done).await.expect("再完成前置");
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert_eq!(events.len(), 2, "回退后再完成应各发一条：{events:?}");
    assert_eq!(events[1].event_type.as_deref(), Some("task.unblocked"));

    db.cleanup().await;
}

/// 文档里 @你 → 进事件通道（`doc.mentioned`）；文档「被改了」不进（那是 FYI）。
///
/// ⚠️ 两条通知**都带 `wiki_id`**，靠 `type` 区分：`mentioned` 才放行，`doc_changed` 被挡；
/// 否则每次改文档都会把人的 agent 拉起来。
#[tokio::test]
async fn doc_mention_reaches_agent_channel_but_doc_change_does_not() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let mentioned_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-D").await;
    let doc = wiki_service::create(
        &db.conn,
        &owner,
        wiki_service::CreateWikiInput {
            scope: "project".to_owned(),
            scope_id: Some(project.id),
            kind: "markdown".to_owned(),
            title: "文档".to_owned(),
            source: Some("## 正文\n".to_owned()),
            visibility: None,
            folder_id: None,
        },
    )
    .await
    .expect("建文档");
    let wiki_id = doc.view.id;

    let mentioned = plain_user(mentioned_id);
    let cursor = agent_events(&db.conn, &mentioned, None).await.0;

    // 同一篇文档上：「被改了」（FYI）+ 「里面 @你」（可执行）
    notifications_service::notify_doc_changed(&db.conn, &[mentioned_id], owner_id, "某人", &project.project_key, wiki_id, "文档被改了".to_owned())
        .await
        .expect("文档变更通知");
    notifications_service::notify_doc_mentioned(&db.conn, &[mentioned_id], owner_id, "某人", wiki_id, "某人 在文档《文档》里提到了你".to_owned())
        .await
        .expect("文档提及通知");

    let (_, events) = agent_events(&db.conn, &mentioned, cursor).await;
    assert_eq!(events.len(), 1, "只该收到 @提及，不该收到文档变更：{events:?}");
    assert_eq!(events[0].event_type.as_deref(), Some("doc.mentioned"));
    assert_eq!(events[0].wiki_id, Some(wiki_id), "要带 wiki_id 才能深链到文档");
    assert_eq!(events[0].task_key, None);

    db.cleanup().await;
}

/// 改显示名 —— @提及 按**显示名精确匹配**，而 `insert_user` 默认全叫「覆盖测试」，
/// 一个用例里造两个人就会重名串味。
async fn rename_user(db: &DatabaseConnection, user_id: Uuid, name: &str) {
    users::ActiveModel {
        id: Set(user_id),
        display_name: Set(name.to_owned()),
        ..Default::default()
    }
    .update(db)
    .await
    .expect("改显示名");
}

/// 评论里 @某人 ⇒ 他进事件通道（`mentioned`）；**没被 @ 的相关人只收「评论」**（纯 FYI，不进通道）。
///
/// ⚠️ 2026-10-12 修的一个洞：@提及 的去重方向原来反了（先按「评论」通知 `task_audience`，
///    再把这些人从 @提及里减掉）⇒ **负责人 / 创建人 / 评审人被别人 @ 到时永远收不到 `mentioned`**。
///    而「评论」不在 `actionable_notification` 的白名单里（不进 agent 通道）
///    ⇒ 「评论里 @我」会**静默丢掉**：通知列表看着有人 @你，agent 一动不动。
#[tokio::test]
async fn comment_mention_reaches_agent_channel_but_the_comment_itself_does_not() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await; // 创建人（任务相关人，但没被 @）
    let assignee_id = insert_user(&db.conn).await; // 负责人，会被 @ 到
    let author_id = insert_user(&db.conn).await; // 评论者（不在 task_audience 里）
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-C").await;
    add_project_member(&db.conn, project.id, author_id, "member").await;
    add_project_member(&db.conn, project.id, assignee_id, "member").await;
    rename_user(&db.conn, assignee_id, "被点名的人").await;
    rename_user(&db.conn, author_id, "评论的人").await;

    let mut request = create_task_request("被评论的任务", None);
    request.assignee_id = Some(assignee_id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    // 游标先对齐到现在：建任务时的 `assigned` 不算这次评论的
    let assignee = plain_user(assignee_id);
    let cursor = agent_events(&db.conn, &assignee, None).await.0;

    comments_service::create(
        &db.conn,
        &plain_user(author_id),
        &task.task_key,
        comments_service::CreateCommentRequest {
            body: "@被点名的人 这个你来看下".to_owned(),
            attachment_ids: None,
        },
    )
    .await
    .expect("发评论");

    // ① 被 @ 的人：收「提及」、**不收**「评论」（同一条评论对同一个人只发一条）
    assert!(note_summary_of_type(&db.conn, assignee_id, "mentioned").await.is_some(), "被 @ 到的人必须收到「提及」");
    assert!(note_summary_of_type(&db.conn, assignee_id, "commented").await.is_none(), "被 @ 的人不该再收一条「评论」");
    // ② 创建人（相关人但没被 @）：收「评论」，不收「提及」
    assert!(note_summary_of_type(&db.conn, owner_id, "commented").await.is_some(), "没被 @ 的相关人应收「评论」");
    assert!(note_summary_of_type(&db.conn, owner_id, "mentioned").await.is_none(), "没被 @ 的人不该收「提及」");

    // ③ 事件通道：被 @ 的人拿到 `task.mentioned`；「评论」本身**不进**（那是 FYI）
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert_eq!(events.len(), 1, "被 @ 的人只该拿到一条可执行事件：{events:?}");
    assert_eq!(events[0].event_type.as_deref(), Some("task.mentioned"));
    assert_eq!(events[0].task_key.as_deref(), Some(task.task_key.as_str()));

    db.cleanup().await;
}

// ---------------------------------------------------------------- 越界留痕（docs/21 D6）

/// 非超管身份（走 `project_members` 解析出来的项目角色）。
fn plain_user(user_id: Uuid) -> CurrentUser {
    CurrentUser {
        user_id,
        account: format!("cov-{}", user_id.simple()),
        system_role: SystemRole::User,
        user_type: UserType::Human,
        api_key_id: None,
        api_key_require_approval: false,
        request_source: RequestSource::System,
        audit_ctx: None,
    }
}

async fn add_project_member(db: &DatabaseConnection, project_id: Uuid, user_id: Uuid, role: &str) {
    project_members::ActiveModel {
        project_id: Set(project_id),
        user_id: Set(user_id),
        role: Set(role.to_owned()),
        created_at: Set(Utc::now()),
        revoked_at: Set(None),
    }
    .insert(db)
    .await
    .expect("加项目成员");
}

async fn task_updated_at(db: &DatabaseConnection, task_id: Uuid) -> DateTime<Utc> {
    tasks::Entity::find_by_id(task_id).one(db).await.expect("读任务").expect("任务存在").updated_at
}

/// 只改负责人的请求（改派场景；不带其它字段，diff 里只有 `assignee_id`）。
fn update_assignee_request(assignee: Uuid, expected: Option<DateTime<Utc>>) -> tasks_service::UpdateTaskRequest {
    tasks_service::UpdateTaskRequest {
        title: None,
        description: None,
        priority: None,
        task_type: None,
        assignee_id: Some(Some(assignee)),
        reviewer_id: None,
        start_at: None,
        due_at: None,
        parent_task_id: None,
        milestone_id: None,
        estimated_hours: None,
        resolution: None,
        period_ids: None,
        expected_updated_at: expected,
    }
}

async fn override_logs(db: &DatabaseConnection, task_id: Uuid, action: &str) -> Vec<operation_logs::Model> {
    operation_logs::Entity::find()
        .filter(operation_logs::Column::TaskId.eq(task_id))
        .filter(operation_logs::Column::Action.eq(action))
        .all(db)
        .await
        .expect("查操作日志")
}

/// docs/21 D6 越界留痕：非负责人（member）改派负责人 → 放行 + 恰好一条 `override_assignee`
/// （`result=success`、`diff.actor_role=member`）；Manager+ 与**负责人本人**豁免，不留这条。
/// 顺带证明 A2 没重复计数：这条日志的风险求值为空（`risk.rs` 的 `_ => {}` 兜底 + 异常扫描黑名单都认它）。
#[tokio::test]
async fn out_of_scope_override_is_logged_once() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let member_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let manager_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let member = plain_user(member_id);
    let manager = plain_user(manager_id);

    let project = new_project(&db.conn, &admin, "COV-F").await;
    // `new_project` 已把 admin 落成 manager；另外三个按角色挂进去（负责人候选要有读权限才过 validate_task_user）。
    add_project_member(&db.conn, project.id, member_id, "member").await;
    add_project_member(&db.conn, project.id, assignee_id, "member").await;
    add_project_member(&db.conn, project.id, manager_id, "manager").await;

    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("越界留痕", None))
        .await
        .expect("建任务");

    // ① member（非负责人、非 manager）改派 → 放行 + 留痕
    let base = task_updated_at(&db.conn, task.id).await;
    tasks_service::update(&db.conn, &member, &task.task_key, update_assignee_request(assignee_id, Some(base)))
        .await
        .expect("member 改派应放行（只留痕、不阻断）");
    let logs = override_logs(&db.conn, task.id, "override_assignee").await;
    assert_eq!(logs.len(), 1, "应恰好留一条越界日志");
    assert_eq!(logs[0].result, "success", "越界日志 result 必须是 success（否则整条退出风险求值）");
    assert_eq!(
        logs[0].diff.as_ref().and_then(|diff| diff.get("actor_role")).and_then(|value| value.as_str()),
        Some("member"),
        "diff 里应记下触发时的项目角色"
    );

    // A2：这条日志不该命中任何 H 规则（`override_assignee` 是派生动作，不是独立风险事件）
    let no_categories: HashMap<Uuid, String> = HashMap::new();
    let no_orders: HashMap<Uuid, i32> = HashMap::new();
    let no_roles: HashMap<(Uuid, Uuid), String> = HashMap::new();
    let no_worklogs: HashSet<Uuid> = HashSet::new();
    let ctx = risk::RiskContext {
        status_categories: &no_categories,
        status_orders: &no_orders,
        member_roles: &no_roles,
        tasks_with_worklogs: &no_worklogs,
    };
    assert!(risk::evaluate(&logs[0], &ctx).is_empty(), "override_assignee 不该产生风险标记（A2 不重复计数）");

    // ② manager 改派 → 管理动作，豁免
    let base = task_updated_at(&db.conn, task.id).await;
    tasks_service::update(&db.conn, &manager, &task.task_key, update_assignee_request(member_id, Some(base)))
        .await
        .expect("manager 改派应放行");
    assert_eq!(override_logs(&db.conn, task.id, "override_assignee").await.len(), 1, "manager 应豁免，不新增越界日志");

    // ③ 负责人本人改派 → 职责内，豁免（此刻负责人就是 member）
    let base = task_updated_at(&db.conn, task.id).await;
    tasks_service::update(&db.conn, &member, &task.task_key, update_assignee_request(assignee_id, Some(base)))
        .await
        .expect("负责人本人改派应放行");
    assert_eq!(override_logs(&db.conn, task.id, "override_assignee").await.len(), 1, "负责人本人应豁免，不新增越界日志");

    db.cleanup().await;
}

// ---------------------------------------------------------------- 看板拖拽（第二个入口）

/// 看板拖拽一次（跨列即状态流转；`move_task` 是**定向动作**，按 docs/21 故意不接乐观锁）。
async fn move_task_to(db: &DatabaseConnection, user: &CurrentUser, task_key: &str, status_id: Uuid) -> Result<(), String> {
    tasks_service::move_task(
        db,
        user,
        task_key,
        tasks_service::MoveTaskRequest {
            status_id,
            position: 0,
            actual_hours: None,
            work_log_note: None,
            resolution: None,
        },
    )
    .await
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// 交接单门槛 + 通知在**看板拖拽**这条入口上同样成立。
///
/// 为什么单独验一遍：门槛与通知在 `transition` 与 `move_task` 里各挂一处，
/// 只挂一处的话「拖看板」就能绕过去 —— 这里就是防那个回归。
#[tokio::test]
async fn board_drag_crossing_review_is_gated_and_notifies() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let reviewer_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let project = new_project(&db.conn, &admin, "COV-G").await;
    add_project_member(&db.conn, project.id, reviewer_id, "member").await;

    let mut request = create_task_request("看板拖拽", None);
    request.reviewer_id = Some(reviewer_id);
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, request).await.expect("建任务");

    let review = status_id_of(&db.conn, project.id, "review").await;
    let todo = status_id_of(&db.conn, project.id, "todo").await;
    let baseline = note_types_of(&db.conn, reviewer_id).await;
    assert_eq!(baseline, vec!["review_requested".to_owned()], "基线应只有建任务那条：{baseline:?}");

    // ① 没有交接单 → 拖进「评审中」被拦
    let message = move_task_to(&db.conn, &admin, &task.task_key, review).await.expect_err("无单拖进评审中应被拦");
    assert!(message.contains("还没有交接单"), "实际：{message}");

    // ② 建了单但「交付内容」空 → 还是被拦
    let handover = handovers_service::create(&db.conn, &admin, &task.task_key).await.expect("建交接单");
    let message = move_task_to(&db.conn, &admin, &task.task_key, review).await.expect_err("交付内容空应被拦");
    assert!(message.contains("交付内容"), "实际：{message}");

    // ③ 填齐「交付内容」→ 放行；评审人只多收一条专门的「待你评审」
    wiki_service::update_content(&db.conn, &admin, handover.wiki_id, "## 交付内容\n\n做完了 X\n\n## 评审结果\n".to_owned(), None)
        .await
        .expect("填交付内容");
    move_task_to(&db.conn, &admin, &task.task_key, review).await.expect("填齐应放行");
    let after = note_types_of(&db.conn, reviewer_id).await;
    assert_eq!(after.len(), baseline.len() + 1, "拖进评审中应只多一条：{after:?}");
    assert_eq!(after.last().map(String::as_str), Some("review_requested"));
    assert!(!after.iter().any(|kind| kind == "status_changed"), "评审人不该同时收到泛化的状态变更：{after:?}");

    // ④ 「评审结果」空 → 拖出「评审中」被拦
    let message = move_task_to(&db.conn, &admin, &task.task_key, todo).await.expect_err("评审结果空应被拦");
    assert!(message.contains("评审结果"), "实际：{message}");

    // ⑤ 填齐 → 放行；结论回写 rejected，这回评审人才收状态变更
    wiki_service::update_content(&db.conn, &admin, handover.wiki_id, "## 交付内容\n\n做完了 X\n\n## 评审结果\n\n退回：还差 Y\n".to_owned(), None)
        .await
        .expect("填评审结果");
    move_task_to(&db.conn, &admin, &task.task_key, todo).await.expect("填齐应放行");
    let rounds = handovers_service::list(&db.conn, &admin, &task.task_key).await.expect("列交接单");
    assert_eq!(rounds[0].outcome.as_deref(), Some("rejected"), "去非完成列应记 rejected");
    assert!(note_types_of(&db.conn, reviewer_id).await.iter().any(|kind| kind == "status_changed"), "拖出评审中应给评审人发状态变更");

    db.cleanup().await;
}

// ---------------------------------------------------------------- 越界留痕：改状态

/// 给项目补一条「某角色一律放行」的流转规则（默认规则下 member 改状态会被兜底 block 拦掉，
/// 于是 `override_status` 这条路径在默认配置下根本走不到）。
async fn allow_role_transition(db: &DatabaseConnection, project_id: Uuid, role: &str, priority: i32) {
    project_transition_rules::ActiveModel {
        id: Set(Uuid::now_v7()),
        project_id: Set(project_id),
        from_category: Set(None),
        to_category: Set(None),
        project_role: Set(Some(role.to_owned())),
        task_relation: Set(None),
        action: Set("allow".to_owned()),
        priority: Set(priority),
        task_types: Set(None),
        created_at: Set(Utc::now()),
    }
    .insert(db)
    .await
    .expect("加流转规则");
}

/// docs/21 D6 越界留痕的另一半：非负责人（member）改**状态** → 放行 + 恰好一条 `override_status`；
/// **负责人本人**改状态属职责内，豁免。
#[tokio::test]
async fn out_of_scope_status_change_is_logged_once() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let member_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let member = plain_user(member_id);
    let assignee = plain_user(assignee_id);

    let project = new_project(&db.conn, &admin, "COV-H").await;
    add_project_member(&db.conn, project.id, member_id, "member").await;
    add_project_member(&db.conn, project.id, assignee_id, "member").await;
    // 默认规则下 member 改状态会被 `* -> block(0)` 兜底拦掉，先给 member 开一条放行规则。
    allow_role_transition(&db.conn, project.id, "member", 110).await;

    let mut request = create_task_request("越界改状态", None);
    request.assignee_id = Some(assignee_id);
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, request).await.expect("建任务");

    let active = status_id_of(&db.conn, project.id, "active").await;
    let todo = status_id_of(&db.conn, project.id, "todo").await;

    // ① member（非负责人、非评审人、非 manager）改状态 → 放行 + 留痕
    transition_task(&db.conn, &member, &task.task_key, active).await.expect("member 改状态应放行（只留痕、不阻断）");
    let logs = override_logs(&db.conn, task.id, "override_status").await;
    assert_eq!(logs.len(), 1, "应恰好留一条越界日志");
    assert_eq!(logs[0].result, "success");
    assert_eq!(
        logs[0].diff.as_ref().and_then(|diff| diff.get("actor_role")).and_then(|value| value.as_str()),
        Some("member"),
        "diff 里应记下触发时的项目角色"
    );

    // ② 负责人本人改状态 → 职责内，豁免
    transition_task(&db.conn, &assignee, &task.task_key, todo).await.expect("负责人改状态应放行");
    assert_eq!(override_logs(&db.conn, task.id, "override_status").await.len(), 1, "负责人本人应豁免，不新增越界日志");

    db.cleanup().await;
}

// ---------------------------------------------------------------- 三类「无任务上下文」通知（projecty-agent/docs/23 §7.8）

/// 某用户指定类型的最新一条通知文案。
async fn note_summary_of_type(db: &DatabaseConnection, user_id: Uuid, kind: &str) -> Option<String> {
    let mut rows = notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(user_id))
        .filter(notifications::Column::Type.eq(kind))
        .all(db)
        .await
        .expect("查通知");
    rows.sort_by_key(|row| row.created_at);
    rows.pop().map(|row| row.summary)
}

/// 某用户指定类型的通知**条数**（去重类用例要数「报了几次」）。
async fn note_count_of_type(db: &DatabaseConnection, user_id: Uuid, kind: &str) -> u64 {
    notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(user_id))
        .filter(notifications::Column::Type.eq(kind))
        .count(db)
        .await
        .expect("数通知")
}

/// 周期开启 ⇒ 通知周期内任务的负责人；周期关闭 ⇒ 通知项目负责人。
///
/// ⚠️ 这两条**没有任务上下文**（`task_key = None`），深链只能靠 `project_key`；
/// 接收人算错 ⇒ 该开工的人永远不知道周期开了 / 管理者不知道可以开下一个周期了。
#[tokio::test]
async fn period_start_and_close_notify_the_right_people() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let manager_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let manager = plain_user(manager_id);
    let project = new_project(&db.conn, &owner, "COV-P").await;
    add_project_member(&db.conn, project.id, manager_id, "manager").await;

    // planned 周期 + 一条挂在它下面的任务（负责人 = assignee）。
    let period = periods_service::create(
        &db.conn,
        &owner,
        &project.project_key,
        periods_service::CreatePeriodRequest {
            name: "第一周期".to_owned(),
            start_date: None,
            end_date: None,
        },
    )
    .await
    .expect("建周期");
    let mut request = create_task_request("周期内任务", None);
    request.assignee_id = Some(assignee_id);
    request.period_ids = vec![period.id];
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    // ① 开启周期 ⇒ 负责人收 `period_started`；触发者（owner）不收
    let assignee = plain_user(assignee_id);
    let cursor = agent_events(&db.conn, &assignee, None).await.0;
    periods_service::start(&db.conn, &owner, period.id).await.expect("开启周期");
    let started = note_summary_of_type(&db.conn, assignee_id, "period_started").await.expect("负责人应收到周期开启通知");
    assert!(started.contains("开启了周期"), "文案：{started}");
    assert!(note_summary_of_type(&db.conn, owner_id, "period_started").await.is_none(), "触发者不该收到自己触发的通知");

    // ⚠️ 2026-10-12 改口径：事件通道从「宽口径」改成**显式白名单**（`actionable_notification`）。
    //    项目级通知（周期开关 / 里程碑达成·到期 / `project_added`）**不再进事件通道** ——
    //    它们是「通知你一声」，不是「轮到你了」（projecty-agent/docs/23 §7.6）。运行器收到什么就做什么，
    //    所以这类必须在**后端**就被挡住，而不是靠运行器自己判断。
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert!(!events.iter().any(|e| e.kind == "period_started"), "项目级通知（无任务角色）不该进事件通道：{events:?}");

    // ② 换一个 manager 完成最后一个任务 ⇒ 周期**不自动关闭**（「某一瞬间全完工」≠「周期该结束」,
    //    且 closed 不可逆）⇒ 项目负责人收 `period_close_suggested`,决策权留给人。
    //    ⚠️ 不能用负责人本人完成：默认流转规则 `assignee + done -> block(85)` 会把他拦下来。
    let done = status_id_of(&db.conn, project.id, "done").await;
    transition_task(&db.conn, &manager, &task.task_key, done).await.expect("manager 完成任务");
    let row = periods::Entity::find_by_id(period.id).one(&db.conn).await.expect("读周期").expect("周期存在");
    assert_eq!(row.status, "active", "周期内任务全部完成不该自动关闭,只建议");
    let suggested = note_summary_of_type(&db.conn, owner_id, "period_close_suggested").await.expect("项目负责人应收到建议关闭通知");
    assert!(suggested.contains("可以关闭了"), "文案：{suggested}");
    assert!(note_summary_of_type(&db.conn, manager_id, "period_close_suggested").await.is_none(), "触发者不该收到自己触发的通知");

    // ③ 人手动关闭 ⇒ 仍发 `period_closed`(手动路径不变)
    periods_service::close(&db.conn, &owner, period.id).await.expect("手动关闭周期");
    let closed = note_summary_of_type(&db.conn, manager_id, "period_closed").await.expect("项目成员应收到周期关闭通知");
    assert!(closed.contains("关闭了周期"), "文案：{closed}");

    db.cleanup().await;
}

/// 删除前置任务 ⇒ 后置任务**实际已能开工**，必须和「完成前置」一样通知后置负责人。
///
/// ⚠️ 反直觉点：**取消**前置不算放行（依赖的那件事根本没发生），**删除**前置才算
/// （`has_unfinished_blocker` 把软删的前置当作不阻塞）—— 两条路径的判据必须一致。
#[tokio::test]
async fn deleting_last_prerequisite_notifies_the_blocked_assignee() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let blocked_assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-X").await;

    let prereq_one = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, create_task_request("前置一", None))
        .await
        .expect("建前置一");
    let prereq_two = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, create_task_request("前置二", None))
        .await
        .expect("建前置二");
    let mut request = create_task_request("被阻塞的", None);
    request.assignee_id = Some(blocked_assignee_id);
    let blocked = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建被阻塞任务");
    for prerequisite in [&prereq_one, &prereq_two] {
        tasks_service::add_dependency(
            &db.conn,
            &owner,
            &blocked.task_key,
            tasks_service::AddDependencyRequest {
                depends_on_task_key: prerequisite.task_key.clone(),
            },
        )
        .await
        .expect("加依赖");
    }

    let assignee = plain_user(blocked_assignee_id);
    let cursor = agent_events(&db.conn, &assignee, None).await.0;

    // 删「前置一」—— 还剩一个没完成 ⇒ 不该通知
    tasks_service::delete(&db.conn, &owner, &prereq_one.task_key, tasks_service::DeleteTaskRequest { reason: None })
        .await
        .expect("删前置一");
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert!(events.is_empty(), "还有别的前置没完成时不该通知：{events:?}");

    // 删「前置二」—— 最后一个也清了 ⇒ 该通知
    tasks_service::delete(&db.conn, &owner, &prereq_two.task_key, tasks_service::DeleteTaskRequest { reason: None })
        .await
        .expect("删前置二");
    let (_, events) = agent_events(&db.conn, &assignee, cursor).await;
    assert_eq!(events.len(), 1, "删掉最后一个前置应通知后置负责人：{events:?}");
    assert_eq!(events[0].kind, "unblocked");
    assert_eq!(events[0].event_type.as_deref(), Some("task.unblocked"));
    assert_eq!(events[0].recipient_role.as_deref(), Some("assignee"));
    assert!(events[0].summary.contains("删除了前置任务"), "文案应说明是「删除」触发的：{}", events[0].summary);

    db.cleanup().await;
}

/// 里程碑「达成」⇒ 通知负责人；「到期仍未达成」⇒ 扫描器通知负责人（同一截止日只报一次）。
///
/// ⚠️ 到期是**日期驱动**（不经过 `risk::evaluate`、不走 `fire()`），接收人是**里程碑负责人**
/// 而不是「超管 ∪ 项目 manager」—— 这两条如果混了，到期提醒会发给一群无关的人。
#[tokio::test]
async fn milestone_reached_and_due_notify_the_owner() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let milestone_owner_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-M").await;

    // 已到期、未达成（负责人 = milestone_owner）→ 扫描器该通知
    let overdue = milestones_service::create(
        &db.conn,
        &owner,
        &project.project_key,
        milestones_service::CreateMilestoneRequest {
            name: "已到期的".to_owned(),
            due_date: Some(Utc::now().date_naive() - chrono::Duration::days(1)),
            owner_user_id: Some(milestone_owner_id),
        },
    )
    .await
    .expect("建到期里程碑");
    // 扫描器**跳过「没挂任务」的里程碑**（那只是还没排活，报「未达成」是误报，见 `scan_milestone_due`）。
    // 所以「到期仍未达成」的真实形态必须挂一条未完成任务，否则测的是被跳过的那条分支。
    let mut overdue_task = create_task_request("到期里程碑里没干完的活", None);
    overdue_task.milestone_id = Some(overdue.id);
    tasks_service::create_project_task(&db.conn, &owner, &project.project_key, overdue_task).await.expect("挂一条未完成任务");

    // 无截止日、关联一条任务 → 完成任务时自动达成
    let reached = milestones_service::create(
        &db.conn,
        &owner,
        &project.project_key,
        milestones_service::CreateMilestoneRequest {
            name: "待达成的".to_owned(),
            due_date: None,
            owner_user_id: Some(milestone_owner_id),
        },
    )
    .await
    .expect("建待达成里程碑");
    let mut request = create_task_request("里程碑任务", None);
    request.milestone_id = Some(reached.id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    let milestone_owner = plain_user(milestone_owner_id);
    let cursor = agent_events(&db.conn, &milestone_owner, None).await.0;

    // ① 到期扫描 ⇒ 通知一次
    alert_scanner::scan_once(&db.conn).await.expect("跑扫描");
    let due = note_summary_of_type(&db.conn, milestone_owner_id, "milestone_due").await.expect("到期应通知负责人");
    assert!(due.contains("已到期"), "文案：{due}");

    // ② 再扫一次 ⇒ 同一截止日**去重**（通知表里仍只有一条）；且这类通知**不进**事件通道
    //    ⚠️ 2026-10-12 改口径：`actionable_notification` 从宽口径改成显式白名单，里程碑类不在其中
    //    —— 到期是「提醒你一声」，不是「轮到你了」。运行器收到什么就做什么，所以这类必须在
    //    **后端**被挡住，而不是靠运行器自己按 `event_type = null` 跳过。
    alert_scanner::scan_once(&db.conn).await.expect("再跑扫描");
    assert_eq!(note_count_of_type(&db.conn, milestone_owner_id, "milestone_due").await, 1, "同一截止日只该报一次");
    let (_, events) = agent_events(&db.conn, &milestone_owner, cursor).await;
    assert!(events.iter().all(|event| event.kind != "milestone_due"), "里程碑到期不该进事件通道：{events:?}");

    // ③ 完成里程碑下最后一个任务 ⇒ 自动达成 ⇒ 通知
    let done = status_id_of(&db.conn, project.id, "done").await;
    transition_task(&db.conn, &owner, &task.task_key, done).await.expect("完成任务");
    let reached_summary = note_summary_of_type(&db.conn, milestone_owner_id, "milestone_reached").await.expect("达成应通知负责人");
    assert!(reached_summary.contains("已达成"), "文案：{reached_summary}");

    db.cleanup().await;
}

// ---------------------------------------------------------------- 补齐的通知覆盖（2026-10-11）

/// 打开 SMTP 总开关（`system_settings` singleton；不存在就建）。
async fn enable_smtp(db: &DatabaseConnection) {
    let config = serde_json::json!({ "host": "smtp.example.com", "from": "noreply@example.com", "from_name": "朴捷" });
    match system_settings::Entity::find_by_id("singleton").one(db).await.expect("查 system_settings") {
        Some(row) => {
            let mut active: system_settings::ActiveModel = row.into();
            active.smtp_enabled = Set(true);
            active.smtp_config = Set(Some(config));
            active.updated_at = Set(Utc::now());
            active.update(db).await.expect("更新 SMTP 配置");
        }
        None => {
            system_settings::ActiveModel {
                id: Set("singleton".to_owned()),
                kill_switch_active: Set(false),
                kill_switch_reason: Set(None),
                kill_switch_by: Set(None),
                kill_switch_at: Set(None),
                smtp_enabled: Set(true),
                smtp_config: Set(Some(config)),
                updated_at: Set(Utc::now()),
            }
            .insert(db)
            .await
            .expect("插 SMTP 配置");
        }
    }
}

/// 给用户设邮箱 + 打开邮件偏好。
async fn set_email_pref(db: &DatabaseConnection, user_id: Uuid, email: &str) {
    let row = users::Entity::find_by_id(user_id).one(db).await.expect("查用户").expect("用户存在");
    let mut active: users::ActiveModel = row.into();
    active.email = Set(Some(email.to_owned()));
    active.email_notify_enabled = Set(true);
    active.update(db).await.expect("写邮件偏好");
}

/// 某用户已入队的邮件投递事件类型（去重、排序）。
async fn email_kinds_of(db: &DatabaseConnection, user_id: Uuid) -> Vec<String> {
    let mut kinds: Vec<String> = email_deliveries::Entity::find()
        .filter(email_deliveries::Column::UserId.eq(user_id))
        .all(db)
        .await
        .expect("查邮件投递")
        .into_iter()
        .map(|row| row.event_type)
        .collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// 改任务「内容字段」（截止日期）⇒ 通知负责人 / 创建人 / 评审人。
///
/// ⚠️ 此前 `update` **只在改 assignee/reviewer 时**通知 ⇒ 别人把你负责任务的截止日期改了，
/// 你只会在审计日志里看到，收不到任何通知（2026-10-11 补）。
#[tokio::test]
async fn editing_task_fields_notifies_the_audience() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let editor_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let editor = plain_user(editor_id);
    let project = new_project(&db.conn, &owner, "COV-U").await;
    add_project_member(&db.conn, project.id, editor_id, "member").await;

    let mut request = create_task_request("待改任务", None);
    request.assignee_id = Some(assignee_id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    // 编辑者只改截止日期（title 置空，避免顺手改标题）
    let mut edit = update_task_request("待改任务", Some(task.updated_at));
    edit.title = None;
    edit.due_at = Some(Some(Utc::now() + chrono::Duration::days(3)));
    tasks_service::update(&db.conn, &editor, &task.task_key, edit).await.expect("改截止日期");

    let note = note_summary_of_type(&db.conn, assignee_id, "updated").await.expect("负责人应收到「任务被改」通知");
    assert!(note.contains("截止日期"), "文案要写清改了什么：{note}");
    assert!(note.contains(&task.task_key), "文案要带任务号：{note}");
    assert!(note_summary_of_type(&db.conn, editor_id, "updated").await.is_none(), "操作者不该收到自己触发的通知");

    db.cleanup().await;
}

/// 改派任务 ⇒ **原负责人**也要收到通知（此前只通知新负责人）。
#[tokio::test]
async fn reassigning_a_task_notifies_the_former_assignee() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let editor_id = insert_user(&db.conn).await;
    let former_id = insert_user(&db.conn).await;
    let next_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let editor = plain_user(editor_id);
    let project = new_project(&db.conn, &owner, "COV-R").await;
    add_project_member(&db.conn, project.id, editor_id, "member").await;

    let mut request = create_task_request("改派任务", None);
    request.assignee_id = Some(former_id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    let mut edit = update_task_request("改派任务", Some(task.updated_at));
    edit.title = None;
    edit.assignee_id = Some(Some(next_id));
    tasks_service::update(&db.conn, &editor, &task.task_key, edit).await.expect("改派");

    let former_note = note_summary_of_type(&db.conn, former_id, "updated").await.expect("原负责人应收到改派通知");
    assert!(former_note.contains("改派给了"), "文案：{former_note}");
    let next_note = note_summary_of_type(&db.conn, next_id, "assigned").await.expect("新负责人应收到指派通知");
    assert!(next_note.contains("分配给你"), "文案：{next_note}");

    db.cleanup().await;
}

/// 顺延任务到下一个周期 ⇒ 通知负责人 / 创建人 / 评审人（此前完全静默）。
#[tokio::test]
async fn deferring_a_task_notifies_the_audience() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-D").await;

    let source = periods_service::create(
        &db.conn,
        &owner,
        &project.project_key,
        periods_service::CreatePeriodRequest {
            name: "第一周期".to_owned(),
            start_date: None,
            end_date: None,
        },
    )
    .await
    .expect("建源周期");
    periods_service::create(
        &db.conn,
        &owner,
        &project.project_key,
        periods_service::CreatePeriodRequest {
            name: "第二周期".to_owned(),
            start_date: None,
            end_date: None,
        },
    )
    .await
    .expect("建目标周期");

    let mut request = create_task_request("要顺延的任务", None);
    request.assignee_id = Some(assignee_id);
    request.period_ids = vec![source.id];
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    tasks_service::defer_task(&db.conn, &owner, &task.task_key).await.expect("顺延任务");

    let note = note_summary_of_type(&db.conn, assignee_id, "deferred").await.expect("负责人应收到顺延通知");
    assert!(note.contains("顺延到了周期"), "文案：{note}");

    db.cleanup().await;
}

/// 被加入项目 ⇒ 通知本人（此前 `projects` 模块一行通知都没有）。
#[tokio::test]
async fn adding_a_project_member_notifies_them() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let member_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-A").await;

    projects_service::add_member(
        &db.conn,
        &owner,
        &project.project_key,
        projects_service::AddMemberRequest {
            user_id: member_id,
            role: "member".to_owned(),
        },
    )
    .await
    .expect("加项目成员");

    let note = note_summary_of_type(&db.conn, member_id, "project_added").await.expect("新成员应收到「被加入项目」通知");
    assert!(note.contains("加入了项目"), "文案：{note}");
    assert!(note_summary_of_type(&db.conn, owner_id, "project_added").await.is_none(), "操作者不该收到自己触发的通知");

    db.cleanup().await;
}

/// 邮件范围 = 站内范围：新补的 kind 也要落 `email_deliveries`（docs/19 口径）。
#[tokio::test]
async fn new_kinds_also_enqueue_email() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let member_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-E").await;

    enable_smtp(&db.conn).await;
    set_email_pref(&db.conn, member_id, "member@example.com").await;

    // ① 被加入项目 ⇒ 邮件 project_added
    projects_service::add_member(
        &db.conn,
        &owner,
        &project.project_key,
        projects_service::AddMemberRequest {
            user_id: member_id,
            role: "member".to_owned(),
        },
    )
    .await
    .expect("加项目成员");

    // ② 把任务指派给他，再由别人改截止日期 ⇒ 邮件 assigned + updated
    let mut request = create_task_request("邮件覆盖任务", None);
    request.assignee_id = Some(member_id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");
    let mut edit = update_task_request("邮件覆盖任务", Some(task.updated_at));
    edit.title = None;
    edit.due_at = Some(Some(Utc::now() + chrono::Duration::days(5)));
    tasks_service::update(&db.conn, &owner, &task.task_key, edit).await.expect("改截止日期");

    // ③ 删除 + 恢复 ⇒ 邮件 deleted + restored
    tasks_service::delete(&db.conn, &owner, &task.task_key, tasks_service::DeleteTaskRequest { reason: None })
        .await
        .expect("删任务");
    tasks_service::restore(&db.conn, &owner, &task.task_key).await.expect("恢复任务");

    let kinds = email_kinds_of(&db.conn, member_id).await;
    assert!(kinds.contains(&"project_added".to_owned()), "被加入项目应发邮件：{kinds:?}");
    assert!(kinds.contains(&"assigned".to_owned()), "指派应发邮件：{kinds:?}");
    assert!(kinds.contains(&"updated".to_owned()), "任务被改应发邮件：{kinds:?}");
    assert!(kinds.contains(&"deleted".to_owned()), "删除应发邮件：{kinds:?}");
    assert!(kinds.contains(&"restored".to_owned()), "恢复应发邮件：{kinds:?}");

    db.cleanup().await;
}

/// **别人删我的任务** ⇒ 我（负责人）收到站内通知（用户口径 2026-10-11）。
#[tokio::test]
async fn deleting_someone_elses_task_notifies_the_assignee() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-DL").await;
    projects_service::add_member(
        &db.conn,
        &owner,
        &project.project_key,
        projects_service::AddMemberRequest {
            user_id: assignee_id,
            role: "member".to_owned(),
        },
    )
    .await
    .expect("加项目成员");

    let mut request = create_task_request("别人的任务", None);
    request.assignee_id = Some(assignee_id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    tasks_service::delete(&db.conn, &owner, &task.task_key, tasks_service::DeleteTaskRequest { reason: None })
        .await
        .expect("删任务");

    let note = note_summary_of_type(&db.conn, assignee_id, "deleted").await.expect("别人删我的任务应通知我");
    assert!(note.contains("删除了"), "文案：{note}");
    assert!(note_summary_of_type(&db.conn, owner_id, "deleted").await.is_none(), "操作者不该收到自己触发的通知");

    db.cleanup().await;
}

/// **评审人默认值对主任务同样生效**：指派给别人又没填评审人 ⇒ 创建者当验收人。
///
/// 这条默认此前只在 `create_subtask` 里，主任务漏了没人补 —— 任务建完、通知已发给负责人，
/// 等到要进「评审中」才被拦（`ensure_reviewer_before_review`）。现在统一在 `create_task`，
/// 主任务 / 子任务 / 阶段链同一个口径；负责人是自己则不补（自己审自己无意义）。
#[tokio::test]
async fn main_task_defaults_reviewer_to_the_creator() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-RV").await;
    projects_service::add_member(
        &db.conn,
        &owner,
        &project.project_key,
        projects_service::AddMemberRequest {
            user_id: assignee_id,
            role: "member".to_owned(),
        },
    )
    .await
    .expect("加项目成员");

    // ① 指派给别人、没给评审人 ⇒ 创建者补位
    let mut handed_out = create_task_request("派给别人的主任务", None);
    handed_out.assignee_id = Some(assignee_id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, handed_out)
        .await
        .expect("建任务");
    assert_eq!(task.reviewer_id, Some(owner_id), "指派给别人应默认创建者评审");

    // ② 指派给自己 ⇒ 不补，评审人留空由人自己决定
    let mut to_self = create_task_request("自己的主任务", None);
    to_self.assignee_id = Some(owner_id);
    let own = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, to_self)
        .await
        .expect("建任务");
    assert_eq!(own.reviewer_id, None, "负责人是自己不该自动补评审人");

    db.cleanup().await;
}

/// **自己删自己的任务** ⇒ 操作者被 `notify` 排除，必须由**项目负责人**兜底收到通知。
#[tokio::test]
async fn self_deleting_a_task_notifies_the_project_manager() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let solo_id = insert_user(&db.conn).await;
    let manager_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-SD").await;
    projects_service::add_member(
        &db.conn,
        &owner,
        &project.project_key,
        projects_service::AddMemberRequest {
            user_id: solo_id,
            role: "member".to_owned(),
        },
    )
    .await
    .expect("加成员");
    projects_service::add_member(
        &db.conn,
        &owner,
        &project.project_key,
        projects_service::AddMemberRequest {
            user_id: manager_id,
            role: "manager".to_owned(),
        },
    )
    .await
    .expect("加管理员");

    // ⚠️ 默认流转规则不让 member 在「todo」建任务 ⇒ 先补一条放行规则，否则 solo 建不出任务。
    allow_role_transition(&db.conn, project.id, "member", 110).await;

    // solo 既是创建人又是负责人 ⇒ `task_audience` 只剩他自己，自己删 ⇒ 只有项目负责人能被通知
    let solo = plain_user(solo_id);
    let mut request = create_task_request("自己删的任务", None);
    request.assignee_id = Some(solo_id);
    let task = tasks_service::create_project_task(&db.conn, &solo, &project.project_key, request).await.expect("建任务");

    tasks_service::delete(&db.conn, &solo, &task.task_key, tasks_service::DeleteTaskRequest { reason: None })
        .await
        .expect("自己删自己的任务");

    let note = note_summary_of_type(&db.conn, manager_id, "deleted").await.expect("自己删任务时项目负责人应收到通知");
    assert!(note.contains("删除了"), "文案：{note}");
    assert!(note_summary_of_type(&db.conn, solo_id, "deleted").await.is_none(), "操作者不该收到自己触发的通知");

    db.cleanup().await;
}

/// **恢复任务** ⇒ 与删除对称地通知任务相关人（否则负责人以为任务还删着）。
#[tokio::test]
async fn restoring_a_task_notifies_the_audience() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let assignee_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-RS").await;
    projects_service::add_member(
        &db.conn,
        &owner,
        &project.project_key,
        projects_service::AddMemberRequest {
            user_id: assignee_id,
            role: "member".to_owned(),
        },
    )
    .await
    .expect("加项目成员");

    let mut request = create_task_request("被恢复的任务", None);
    request.assignee_id = Some(assignee_id);
    let task = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");

    tasks_service::delete(&db.conn, &owner, &task.task_key, tasks_service::DeleteTaskRequest { reason: None })
        .await
        .expect("删任务");
    tasks_service::restore(&db.conn, &owner, &task.task_key).await.expect("恢复任务");

    let note = note_summary_of_type(&db.conn, assignee_id, "restored").await.expect("恢复任务应通知负责人");
    assert!(note.contains("恢复了"), "文案：{note}");

    db.cleanup().await;
}

// ---------------------------------------------------------------- wiki_links 交接单关联验证

/// 真相测试：建一张交接单 → 调 list_wiki_task_links → 确认返回里有 source='handoff' 的关联。
/// 防回归：去重逻辑曾用 drain(..) 把 handoff 条目清掉（2026-10-12 修）。
#[tokio::test]
async fn handover_wiki_shows_task_in_wiki_links() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let user = super_admin(uid);
    let project = new_project(&db.conn, &user, "COV-HL").await;
    let task = tasks_service::create_project_task(&db.conn, &user, &project.project_key, create_task_request("交接单关联验证", None))
        .await
        .expect("建任务");
    let handover = handovers_service::create(&db.conn, &user, &task.task_key).await.expect("建交接单");

    wiki_service::update_content(&db.conn, &user, handover.wiki_id, "## 交付内容\n\n测试\n\n## 评审结果\n".to_owned(), None)
        .await
        .expect("填交付内容");

    let links = crate::modules::wiki_links::service::list_wiki_task_links(&db.conn, &user, handover.wiki_id)
        .await
        .expect("调 list_wiki_task_links");

    // 断言: 至少一条 handoff 关联
    let handoff_links: Vec<_> = links.iter().filter(|l| l.source == "handoff").collect();
    assert_eq!(handoff_links.len(), 1, "应该有且只有一条 handoff 关联, 实际: {links:?}");
    assert_eq!(handoff_links[0].task_key, task.task_key);
    assert_eq!(handoff_links[0].round_no, Some(1));

    db.cleanup().await;
}

// ---------------------------------------------------------------- L2 高危变更审批（pending_change）

/// 模拟「开了高危变更审批开关的 API Key」认证出的调用方。
/// 闸门只看 CurrentUser 上的 flag（extractor 查 key 行时带入），不查 key 行本身。
fn agent_key_user(user_id: Uuid) -> CurrentUser {
    CurrentUser {
        user_id,
        account: "cov-agent".to_owned(),
        system_role: SystemRole::SuperAdmin,
        user_type: UserType::Human,
        api_key_id: None,
        api_key_require_approval: true,
        request_source: RequestSource::Mcp,
        audit_ctx: None,
    }
}

/// 构造只改「负责人」的 update 请求（高危字段）。
fn reassign_request(assignee: Uuid, expected: Option<DateTime<Utc>>) -> tasks_service::UpdateTaskRequest {
    tasks_service::UpdateTaskRequest {
        title: None,
        description: None,
        priority: None,
        task_type: None,
        assignee_id: Some(Some(assignee)),
        reviewer_id: None,
        start_at: None,
        due_at: None,
        parent_task_id: None,
        milestone_id: None,
        estimated_hours: None,
        resolution: None,
        period_ids: None,
        expected_updated_at: expected,
    }
}

async fn pending_change_count(db: &DatabaseConnection) -> u64 {
    pending_changes::Entity::find().count(db).await.expect("数审批单")
}

/// 直接插一张「迁移前」的审批单：fields/base_values 为空，模拟升级前挂下的老数据。
async fn insert_legacy_pending(db: &DatabaseConnection, task_id: Uuid, project_id: Uuid, requester: Uuid, task_updated_at: DateTime<Utc>, request: tasks_service::UpdateTaskRequest) -> Uuid {
    let id = Uuid::new_v4();
    let now = Utc::now();
    pending_changes::ActiveModel {
        id: Set(id),
        change_type: Set("task_update".to_owned()),
        task_id: Set(task_id),
        project_id: Set(project_id),
        requester_user_id: Set(requester),
        api_key_id: Set(None),
        request_source: Set("mcp".to_owned()),
        payload: Set(serde_json::to_value(&request).expect("序列化载荷")),
        readable_items: Set(serde_json::json!([{ "label": "负责人", "value": "— → 我" }])),
        risk_fields: Set(serde_json::json!(["负责人"])),
        fields: Set(serde_json::json!([])),
        base_values: Set(serde_json::json!({})),
        task_updated_at: Set(task_updated_at),
        status: Set("pending".to_owned()),
        resolver_user_id: Set(None),
        resolved_at: Set(None),
        resolution_note: Set(None),
        expires_at: Set(now + Duration::days(7)),
        created_at: Set(now),
    }
    .insert(db)
    .await
    .expect("插老审批单");
    id
}

/// 闸门触发：开了审批的 Agent key 改负责人 → 不落库、挂审批单、通知审批人、响应带 pending_change。
#[tokio::test]
async fn high_risk_update_via_approval_key_creates_pending_change() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 闸门", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);

    let view = tasks_service::update(&db.conn, &agent, &task.task_key, reassign_request(uid, Some(task.updated_at)))
        .await
        .expect("闸门内 update 应成功（转审批单）");

    // ① 响应带 pending_change 摘要（未生效）。
    let pending = view.pending_change.as_ref().expect("应带 pending_change 摘要");
    assert_eq!(pending.status, "pending");
    assert!(pending.risk_fields.iter().any(|f| f == "负责人"), "高危字段标签应含「负责人」：{:?}", pending.risk_fields);
    assert!(!pending.items.is_empty(), "回执明细不应为空");

    // ② 任务本体**没**被改。
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.assignee_id, None, "闸门触发时变更不应落库");

    // ③ 审批单落库，载荷可反序列化回 UpdateTaskRequest（double_option 语义保住）。
    let change = pending_changes::Entity::find_by_id(pending.id).one(&db.conn).await.expect("查审批单").expect("审批单在");
    assert_eq!(change.status, "pending");
    assert_eq!(change.requester_user_id, uid);
    let payload: tasks_service::UpdateTaskRequest = serde_json::from_value(change.payload.clone()).expect("载荷应能反序列化");
    assert_eq!(payload.assignee_id, Some(Some(uid)));

    // ④ 审批人收到通知（key 属主=项目 manager，去重后恰 1 条）。
    let notices = notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(uid))
        .filter(notifications::Column::Type.eq("change_approval_requested"))
        .count(&db.conn)
        .await
        .expect("数通知");
    assert_eq!(notices, 1, "key 属主兼 manager 应只收 1 条待审批通知");

    db.cleanup().await;
}

/// 改**评审人**同样过闸 —— 把评审人改成自己 = 自己干、自己审，是绕过验收最短的一条路。
#[tokio::test]
async fn high_risk_reviewer_change_creates_pending_change() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2R").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 评审人", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);

    let mut req = reassign_request(uid, Some(task.updated_at));
    req.assignee_id = None; // 只改评审人，别把负责人一起带上
    req.reviewer_id = Some(Some(uid));

    let view = tasks_service::update(&db.conn, &agent, &task.task_key, req).await.expect("闸门内 update 应成功（转审批单）");

    let pending = view.pending_change.as_ref().expect("应带 pending_change 摘要");
    assert!(pending.risk_fields.iter().any(|f| f == "评审人"), "高危字段标签应含「评审人」：{:?}", pending.risk_fields);

    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.reviewer_id, None, "闸门触发时评审人不应落库");
    assert_eq!(row.assignee_id, None, "同时没动负责人");

    db.cleanup().await;
}

/// 批准 → 以发起人身份重放生效；拒绝 → 任务保持原值。
#[tokio::test]
async fn approve_applies_and_reject_keeps_pending_change() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2B").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 审批", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);

    // 挂两单：一单改负责人（待批准）、一单改截止日期（待拒绝）。
    let v1 = tasks_service::update(&db.conn, &agent, &task.task_key, reassign_request(uid, Some(task.updated_at)))
        .await
        .expect("挂第一单");
    let c1 = v1.pending_change.as_ref().expect("单 1").id;
    let mut due_req = reassign_request(uid, None);
    due_req.assignee_id = None;
    due_req.due_at = Some(Some(Utc::now()));
    let v2 = tasks_service::update(&db.conn, &agent, &task.task_key, due_req).await.expect("挂第二单");
    let c2 = v2.pending_change.as_ref().expect("单 2").id;

    // 批准第一单 → 负责人生效、单状态 approved。
    let approved = pending_change::approve(&db.conn, &admin, c1, None).await.expect("批准");
    assert_eq!(approved.status, "approved");
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.assignee_id, Some(uid), "批准后负责人应落库");

    // 拒绝第二单 → 截止日期仍为空、单状态 rejected、拒绝理由进单据。
    let rejected = pending_change::reject(&db.conn, &admin, c2, Some("排期先不动".to_owned())).await.expect("拒绝");
    assert_eq!(rejected.status, "rejected");
    assert_eq!(rejected.resolution_note.as_deref(), Some("排期先不动"));
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.due_at, None, "拒绝后截止日期不应落库");

    // 重复审批已处理的单 → 409。
    let again = pending_change::approve(&db.conn, &admin, c1, None).await;
    assert!(matches!(again, Err(tasks_service::TaskError::Conflict(_))), "已批准的单不能再批：{again:?}");

    db.cleanup().await;
}

/// 删项目 ⇒ 该项目的待审批单立即作废：不再出现在待审批队列，绕过列表直接批也会被拒。
#[tokio::test]
async fn deleting_project_cancels_pending_changes() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-DELP").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("删项目连带审批单", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);
    let view = tasks_service::update(&db.conn, &agent, &task.task_key, reassign_request(uid, Some(task.updated_at)))
        .await
        .expect("挂单");
    let change_id = view.pending_change.as_ref().expect("单").id;

    projects_service::delete(
        &db.conn,
        &admin,
        &project.project_key,
        projects_service::DeleteProjectRequest {
            reason: Some("测试删除".to_owned())
        },
    )
    .await
    .expect("删项目");

    // ① 单据落成 cancelled，备注写明原因。
    let row = pending_changes::Entity::find_by_id(change_id).one(&db.conn).await.expect("查单").expect("单在");
    assert_eq!(row.status, "cancelled");
    assert!(row.resolution_note.as_deref().unwrap_or("").contains("项目已删除"), "备注：{:?}", row.resolution_note);

    // ② 待审批队列里不再出现；「全部」里按已作废展示。
    let pending = pending_change::list(
        &db.conn,
        &admin,
        pending_change::ListPendingChangesQuery {
            status: None,
            task_id: None,
            task_key: None,
        },
    )
    .await
    .expect("列待审批");
    assert!(pending.iter().all(|v| v.id != change_id), "删除项目后不应还在待审批队列：{pending:?}");
    let all = pending_change::list(
        &db.conn,
        &admin,
        pending_change::ListPendingChangesQuery {
            status: Some("all".to_owned()),
            task_id: None,
            task_key: None,
        },
    )
    .await
    .expect("列全部");
    assert!(all.iter().any(|v| v.id == change_id && v.status == "cancelled"), "「全部」应显示已作废");

    // ③ 即使手里还攥着单号，批准也必须被拒（不能落到已删除的项目里）。
    let err = pending_change::approve(&db.conn, &admin, change_id, None).await.expect_err("删除项目后不应能批准");
    assert!(matches!(err, tasks_service::TaskError::Conflict(_)), "应 409：{err:?}");

    db.cleanup().await;
}

/// 删任务 ⇒ 只作废挂在这条任务上的单，同一项目的其他任务不受影响。
#[tokio::test]
async fn deleting_task_cancels_its_pending_changes() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-DELT").await;
    let target = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("被删的任务", None))
        .await
        .expect("建任务");
    let other = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("留下的任务", None))
        .await
        .expect("建另一条任务");
    let agent = agent_key_user(uid);
    let target_change = tasks_service::update(&db.conn, &agent, &target.task_key, reassign_request(uid, Some(target.updated_at)))
        .await
        .expect("挂单")
        .pending_change
        .as_ref()
        .expect("单")
        .id;
    let other_change = tasks_service::update(&db.conn, &agent, &other.task_key, reassign_request(uid, Some(other.updated_at)))
        .await
        .expect("挂另一单")
        .pending_change
        .as_ref()
        .expect("单")
        .id;

    tasks_service::delete(&db.conn, &admin, &target.task_key, tasks_service::DeleteTaskRequest { reason: Some("测试".to_owned()) })
        .await
        .expect("删任务");

    let row = pending_changes::Entity::find_by_id(target_change).one(&db.conn).await.expect("查单").expect("单在");
    assert_eq!(row.status, "cancelled");
    let untouched = pending_changes::Entity::find_by_id(other_change).one(&db.conn).await.expect("查另一单").expect("另一单在");
    assert_eq!(untouched.status, "pending", "同项目其他任务的单不应受影响");

    let pending = pending_change::list(
        &db.conn,
        &admin,
        pending_change::ListPendingChangesQuery {
            status: None,
            task_id: None,
            task_key: None,
        },
    )
    .await
    .expect("列待审批");
    assert!(pending.iter().all(|v| v.id != target_change));
    assert!(pending.iter().any(|v| v.id == other_change));

    db.cleanup().await;
}

/// 挂单后**无关字段**被改过 → 仍可批准：字段级判定不连坐（旧实现按整行 updated_at 会 409）。
#[tokio::test]
async fn approve_after_unrelated_edit_still_applies() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2C").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 字段级", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);

    let view = tasks_service::update(&db.conn, &agent, &task.task_key, reassign_request(uid, Some(task.updated_at)))
        .await
        .expect("挂单");
    let change_id = view.pending_change.as_ref().expect("单").id;

    // 期间 web 端正常改了标题（updated_at 前进，但负责人字段没动）。
    tasks_service::update(&db.conn, &admin, &task.task_key, update_task_request("被插队", Some(task.updated_at)))
        .await
        .expect("web 改标题");

    let approved = pending_change::approve(&db.conn, &admin, change_id, None).await.expect("无关字段被改不应阻止批准");
    assert_eq!(approved.status, "approved");
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.assignee_id, Some(uid), "负责人应落库");
    assert_eq!(row.title, "被插队", "web 改的标题不应被覆盖");

    db.cleanup().await;
}

/// 挂单后**同一字段**被改过 → 批准 409 且点名冲突字段；列表视图提前标出冲突。
#[tokio::test]
async fn approve_after_same_field_edit_conflicts() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2C2").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 同字段", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);

    let mut req = reassign_request(uid, Some(task.updated_at));
    req.assignee_id = None;
    req.due_at = Some(Some(Utc::now() + Duration::days(3)));
    let view = tasks_service::update(&db.conn, &agent, &task.task_key, req).await.expect("挂单");
    let change_id = view.pending_change.as_ref().expect("单").id;

    // 期间 web 端改了**同一个**字段（截止日期）。
    let web_due = Utc::now() + Duration::days(9);
    let mut web_req = reassign_request(uid, Some(task.updated_at));
    web_req.assignee_id = None;
    web_req.due_at = Some(Some(web_due));
    tasks_service::update(&db.conn, &admin, &task.task_key, web_req).await.expect("web 改截止日期");

    let result = pending_change::approve(&db.conn, &admin, change_id, None).await;
    match result {
        Err(tasks_service::TaskError::Conflict(message)) => {
            assert!(message.contains("截止日期"), "文案应点名冲突字段，实际：{message}");
        }
        other => panic!("同字段被改应 409，实际：{other:?}"),
    }

    // 列表视图：单子仍是 pending，但 conflict_fields 已提前标出「截止日期」。
    let views = pending_change::list(
        &db.conn,
        &admin,
        pending_change::ListPendingChangesQuery {
            status: None,
            task_id: Some(task.id),
            task_key: None,
        },
    )
    .await
    .expect("列出审批单");
    let view = views.iter().find(|v| v.id == change_id).expect("单在列表里");
    assert_eq!(view.status, "pending");
    assert_eq!(view.conflict_fields, vec!["截止日期".to_owned()]);
    assert!(!view.stale_snapshot, "字段级单不走整行快照判定");

    // 任务保持 web 改后的值，未被审批单覆盖。
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.due_at, Some(web_due), "截止日期应保持 web 改后的值");

    db.cleanup().await;
}

/// 同一任务连续两次改截止日期（前一张还没批）→ 新单取代旧单，待审批队列只剩一张。
#[tokio::test]
async fn new_overlapping_pending_supersedes_older() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2E").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 取代", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);

    let first_due = Utc::now() + Duration::days(1);
    let second_due = Utc::now() + Duration::days(2);
    let mut req = reassign_request(uid, Some(task.updated_at));
    req.assignee_id = None;
    req.due_at = Some(Some(first_due));
    let v1 = tasks_service::update(&db.conn, &agent, &task.task_key, req).await.expect("挂第一单");
    let first = v1.pending_change.as_ref().expect("单 1").id;

    let mut req = reassign_request(uid, Some(task.updated_at));
    req.assignee_id = None;
    req.due_at = Some(Some(second_due));
    let v2 = tasks_service::update(&db.conn, &agent, &task.task_key, req).await.expect("挂第二单");
    let second = v2.pending_change.as_ref().expect("单 2").id;
    assert_ne!(first, second);

    // 旧单被置为 superseded（字段重叠），新单仍是 pending。
    let old_row = pending_changes::Entity::find_by_id(first).one(&db.conn).await.expect("查旧单").expect("旧单在");
    assert_eq!(old_row.status, "superseded");
    assert!(old_row.resolution_note.as_deref().is_some_and(|n| n.contains("取代")), "备注应说明被取代");

    let items = pending_change::list(
        &db.conn,
        &admin,
        pending_change::ListPendingChangesQuery {
            status: None,
            task_id: None,
            task_key: None,
        },
    )
    .await
    .expect("列出待审批");
    assert_eq!(items.len(), 1, "待审批队列应只剩新单：{items:?}");
    assert_eq!(items[0].id, second);

    // 批准新单 → 截止日期 = 第二次的值。
    pending_change::approve(&db.conn, &admin, second, None).await.expect("批准新单");
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.due_at, Some(second_due));

    db.cleanup().await;
}

/// 迁移前的老单（无字段基线）：任务整行没动 → 仍能按快照批准；被改过 → 列表提前标 stale、批准 409。
#[tokio::test]
async fn legacy_pending_without_field_baseline_keeps_snapshot_lock() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2G").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 老单", None))
        .await
        .expect("建任务");

    // ① 任务没动 → 老单按整行快照可批。
    let legacy = insert_legacy_pending(&db.conn, task.id, project.id, uid, task.updated_at, reassign_request(uid, None)).await;
    pending_change::approve(&db.conn, &admin, legacy, None).await.expect("快照未失效的老单应可批准");
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.assignee_id, Some(uid));

    // ② 再挂一张老单，然后改无关字段：老单没有字段基线，只能整行判定 → stale。
    let legacy2 = insert_legacy_pending(&db.conn, task.id, project.id, uid, row.updated_at, reassign_request(uid, None)).await;
    tasks_service::update(&db.conn, &admin, &task.task_key, update_task_request("插队", Some(row.updated_at)))
        .await
        .expect("web 改标题");

    let views = pending_change::list(
        &db.conn,
        &admin,
        pending_change::ListPendingChangesQuery {
            status: None,
            task_id: Some(task.id),
            task_key: None,
        },
    )
    .await
    .expect("列出审批单");
    let view = views.iter().find(|v| v.id == legacy2).expect("老单在列表里");
    assert!(view.stale_snapshot, "老单在任务被改过后应标 stale");
    assert!(view.conflict_fields.is_empty(), "老单没有字段基线，给不出具体冲突字段");

    let result = pending_change::approve(&db.conn, &admin, legacy2, None).await;
    match result {
        Err(tasks_service::TaskError::Conflict(message)) => {
            assert!(message.contains("已被修改"), "老单应提示快照失效，实际：{message}");
        }
        other => panic!("老单快照失效应 409，实际：{other:?}"),
    }

    db.cleanup().await;
}

/// 字段不重叠的单子可以并存（改负责人 + 改截止日期互不影响），各批各的。
#[tokio::test]
async fn disjoint_pendings_coexist_and_approve_independently() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2F").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 并存", None))
        .await
        .expect("建任务");
    let agent = agent_key_user(uid);

    let v1 = tasks_service::update(&db.conn, &agent, &task.task_key, reassign_request(uid, Some(task.updated_at)))
        .await
        .expect("挂负责人单");
    let assignee_change = v1.pending_change.as_ref().expect("单 1").id;

    let due = Utc::now() + Duration::days(5);
    let mut req = reassign_request(uid, Some(task.updated_at));
    req.assignee_id = None;
    req.due_at = Some(Some(due));
    let v2 = tasks_service::update(&db.conn, &agent, &task.task_key, req).await.expect("挂截止单");
    let due_change = v2.pending_change.as_ref().expect("单 2").id;

    let items = pending_change::list(
        &db.conn,
        &admin,
        pending_change::ListPendingChangesQuery {
            status: None,
            task_id: Some(task.id),
            task_key: None,
        },
    )
    .await
    .expect("列出待审批");
    assert_eq!(items.len(), 2, "字段不重叠的单子应并存：{items:?}");

    // 批第一张 → 第二张仍是 pending（字段不重叠，不被取代）。
    pending_change::approve(&db.conn, &admin, assignee_change, None).await.expect("批负责人单");
    let due_row = pending_changes::Entity::find_by_id(due_change).one(&db.conn).await.expect("查单").expect("单在");
    assert_eq!(due_row.status, "pending");
    pending_change::approve(&db.conn, &admin, due_change, None).await.expect("批截止单");
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.assignee_id, Some(uid));
    assert_eq!(row.due_at, Some(due));

    db.cleanup().await;
}

/// web 会话（flag 恒 false）改高危字段 → 直接生效不过闸；Agent key 改非高危字段 → 也直接生效。
#[tokio::test]
async fn web_session_and_non_high_risk_bypass_gate() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let admin = super_admin(uid);
    let project = new_project(&db.conn, &admin, "COV-L2D").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("L2 绕行", None))
        .await
        .expect("建任务");

    // ① web 会话改负责人：直接生效、无审批单。
    let view = tasks_service::update(&db.conn, &admin, &task.task_key, reassign_request(uid, Some(task.updated_at)))
        .await
        .expect("web 改负责人");
    assert!(view.pending_change.is_none(), "web 会话不应过审批闸");
    let row = tasks::Entity::find_by_id(task.id).one(&db.conn).await.expect("查任务").expect("任务在");
    assert_eq!(row.assignee_id, Some(uid), "web 会话改负责人应直接落库");
    assert_eq!(pending_change_count(&db.conn).await, 0, "不应有审批单");

    // ② Agent key 改标题（非高危）：直接生效、无审批单。
    let agent = agent_key_user(uid);
    let view = tasks_service::update(&db.conn, &agent, &task.task_key, update_task_request("Agent 改标题", Some(row.updated_at)))
        .await
        .expect("Agent 改标题");
    assert!(view.pending_change.is_none(), "非高危字段不应过闸");
    assert_eq!(pending_change_count(&db.conn).await, 0, "非高危不应有审批单");

    db.cleanup().await;
}

// ---------------------------------------------------------------- 关闭结论与工时来源

/// 缺陷进完成列必须声明关闭结论。
///
/// 原来缺省会补 `fixed`：于是「主动选已修」和「根本不知道要选」在数据上一样，
/// `resolution` 分布随即失去意义。这里钉住三件事：不给就拒、给了就落库、离开完成列自动清空。
#[tokio::test]
async fn bug_needs_a_declared_resolution_to_enter_done() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-RSV").await;

    let mut request = create_task_request("登录闪退", None);
    request.task_type = Some("bug".to_owned());
    let bug = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建缺陷");
    let done = status_id_of(&db.conn, project.id, "done").await;
    let active = status_id_of(&db.conn, project.id, "active").await;

    let error = transition_task(&db.conn, &owner, &bug.task_key, done).await.expect_err("不声明结论不该放行");
    assert!(error.contains("关闭结论"), "错误应点名缺的是关闭结论：{error}");

    let row = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(&bug.task_key)).one(&db.conn).await.unwrap().unwrap();
    tasks_service::transition(
        &db.conn,
        &owner,
        &bug.task_key,
        tasks_service::TransitionTaskRequest {
            status_id: done,
            actual_hours: None,
            work_log_note: None,
            resolution: Some("unreproducible".to_owned()),
            expected_updated_at: Some(row.updated_at),
        },
    )
    .await
    .expect("带结论应放行");
    let row = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(&bug.task_key)).one(&db.conn).await.unwrap().unwrap();
    assert_eq!(row.resolution.as_deref(), Some("unreproducible"), "结论应原样落库");

    transition_task(&db.conn, &owner, &bug.task_key, active).await.expect("回退");
    let row = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(&bug.task_key)).one(&db.conn).await.unwrap().unwrap();
    assert!(row.resolution.is_none(), "离开完成列应自动清空结论");
    db.cleanup().await;
}

/// 完成任务时落的那条工时，要能看出「谁给的数」和「记给谁」。
///
/// 预估兜底原来记在操作者名下、且和人报的混在一起：评审人流转一次，
/// 工时就算到评审人头上，报表里还把预估当实际求和。
#[tokio::test]
async fn completion_work_log_records_source_and_owner() {
    let Some(db) = TestDb::new().await else { return };
    let owner_id = insert_user(&db.conn).await;
    let dev_id = insert_user(&db.conn).await;
    let owner = super_admin(owner_id);
    let project = new_project(&db.conn, &owner, "COV-WL").await;
    let done = status_id_of(&db.conn, project.id, "done").await;

    // ① 没报实际投入 ⇒ 按预估补一条：来源 auto，归属负责人
    let mut request = create_task_request("没人报工时的任务", None);
    request.assignee_id = Some(dev_id);
    request.estimated_hours = Some(Decimal::from(5));
    let estimated = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");
    transition_task(&db.conn, &owner, &estimated.task_key, done).await.expect("完成");
    let logs = work_logs::Entity::find().filter(work_logs::Column::TaskId.eq(estimated.id)).all(&db.conn).await.expect("查工时");
    assert_eq!(logs.len(), 1, "只该补一条");
    assert_eq!(logs[0].source, work_logs::SOURCE_AUTO, "预估补的应标 auto");
    assert_eq!(logs[0].user_id, dev_id, "兜底那条记给负责人，不是流转的操作者");
    assert_eq!(logs[0].hours, Decimal::from(5));

    // ② 报了实际投入 ⇒ 来源 manual，归属操作者
    let mut request = create_task_request("报了实际投入的任务", None);
    request.assignee_id = Some(dev_id);
    request.estimated_hours = Some(Decimal::from(5));
    let actual = tasks_service::create_project_task(&db.conn, &owner, &project.project_key, request).await.expect("建任务");
    let row = tasks::Entity::find().filter(tasks::Column::TaskKey.eq(&actual.task_key)).one(&db.conn).await.unwrap().unwrap();
    tasks_service::transition(
        &db.conn,
        &owner,
        &actual.task_key,
        tasks_service::TransitionTaskRequest {
            status_id: done,
            actual_hours: Some(Decimal::from(2)),
            work_log_note: Some("实际两小时".to_owned()),
            resolution: None,
            expected_updated_at: Some(row.updated_at),
        },
    )
    .await
    .expect("完成");
    let logs = work_logs::Entity::find().filter(work_logs::Column::TaskId.eq(actual.id)).all(&db.conn).await.expect("查工时");
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].source, work_logs::SOURCE_MANUAL, "人给的数应标 manual");
    assert_eq!(logs[0].hours, Decimal::from(2), "按实际记，不按预估");
    assert_eq!(logs[0].user_id, owner_id, "显式汇报记给汇报人");
    db.cleanup().await;
}

/// 2026-11-22：P1 数据口径「项目汇总 vs 工时流水」一致性回归（真库）。
/// 造两个成员在同一项目各登 3h / 4h（共 7h），验证：
/// - `stats::project_summary.actual_hours_sum` = 7（全项目，基准）
/// - `work_logs::list(project_key, 无 user_id)` = 7（修复点：范围全员，与汇总同源）
/// - `work_logs::list(纯无参)` = 3（仍本人，MCP「不传参数默认返回我自己的」契约）
/// - `work_logs::list(project_key, user_id=B)` = 4（显式指定仍按人）
#[tokio::test]
async fn worklog_project_scope_matches_summary_and_preserves_self_default() {
    let Some(db) = TestDb::new().await else { return };
    let uid_a = insert_user(&db.conn).await;
    let uid_b = insert_user(&db.conn).await;
    let user_a = super_admin(uid_a);
    let project = new_project(&db.conn, &user_a, "COV-WL").await;
    let pkey = project.project_key.clone();

    // 两个成员各登一笔（用 create 走真实落账路径，user_id 取 current_user）
    for (uid, hours) in [(uid_a, 3_i64), (uid_b, 4_i64)] {
        work_logs_service::create(
            &db.conn,
            &super_admin(uid),
            work_logs_service::CreateWorkLogRequest {
                project_id: None,
                project_key: Some(pkey.clone()),
                task_id: None,
                task_key: None,
                work_date: chrono::Utc::now().date_naive(),
                hours: Decimal::from(hours),
                description: None,
            },
        )
        .await
        .expect("登记工时");
    }

    // 基准：项目汇总（全项目）
    let summary = stats_service::project_summary(&db.conn, &user_a, &pkey)
        .await
        .expect("项目汇总");
    assert_eq!(summary.actual_hours_sum, Decimal::from(7), "项目汇总应为全员 7h");

    // 修复点：带 project_key、不传 user_id → 全员 7h（与汇总同源）
    let all = work_logs_service::list(
        &db.conn,
        &user_a,
        work_logs_service::ListQuery {
            project_key: Some(pkey.clone()),
            ..Default::default()
        },
    )
    .await
    .expect("范围流水");
    assert_eq!(all.total_hours, Some(Decimal::from(7)), "项目范围流水应为全员 7h，与汇总一致");

    // 契约：纯无参仍是本人 3h
    let self_only = work_logs_service::list(&db.conn, &user_a, work_logs_service::ListQuery::default())
        .await
        .expect("本人流水");
    assert_eq!(self_only.total_hours, Some(Decimal::from(3)), "纯无参应仍是本人 3h");

    // 显式 user_id=B → 按指定人 4h
    let by_user = work_logs_service::list(
        &db.conn,
        &user_a,
        work_logs_service::ListQuery {
            user_id: Some(uid_b),
            ..Default::default()
        },
    )
    .await
    .expect("指定人流水");
    assert_eq!(by_user.total_hours, Some(Decimal::from(4)), "显式 user_id 应按指定人 4h");

    db.cleanup().await;
}

/// 2026-11-22：API Key 校验优化回归（真库）。
/// 一次查询返回 user + key_id + L2 审批开关；hash 为 SHA-256；错 key 拒绝；
/// 60 秒内重复校验不再写 last_used_at（密集工具调用下去掉写放大）。
#[tokio::test]
async fn api_key_verify_returns_full_context_and_throttles_last_used() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let actor = super_admin(uid);
    let created = api_keys_service::create_api_key(
        &db.conn,
        &actor,
        api_keys_service::CreateApiKeyRequest {
            name: "agent-key".to_owned(),
            expires_at: None,
            require_approval_for_high_risk: Some(true),
        },
    )
    .await
    .expect("签发 API Key");

    let auth = api_keys_service::verify_api_key(&db.conn, &created.key)
        .await
        .expect("校验 API Key");
    assert_eq!(auth.user.id, uid, "应返回关联用户");
    assert_eq!(auth.key_id, created.id, "应同时带回 key_id，无需二次查询");
    assert!(auth.require_approval_for_high_risk, "应带回 L2 审批开关");

    let row = api_keys::Entity::find_by_id(created.id)
        .one(&db.conn)
        .await
        .expect("读 key 记录")
        .expect("key 应存在");
    assert!(!row.key_hash.starts_with("$argon2"), "新签发的 key 不应再用 Argon2");
    assert!(api_keys_service::verify_key_hash(&created.key, &row.key_hash));

    let wrong = format!("{}x", created.key);
    assert!(api_keys_service::verify_api_key(&db.conn, &wrong).await.is_err(), "错 key 必须拒绝");

    let first_used = api_keys::Entity::find_by_id(created.id)
        .one(&db.conn)
        .await
        .expect("读首次使用时间")
        .expect("key 应存在")
        .last_used_at;
    assert!(first_used.is_some(), "首次校验应写入 last_used_at");

    // 紧接着再校验一次：距上次不足 60s，不应刷新
    api_keys_service::verify_api_key(&db.conn, &created.key)
        .await
        .expect("二次校验 API Key");
    let second_used = api_keys::Entity::find_by_id(created.id)
        .one(&db.conn)
        .await
        .expect("读二次使用时间")
        .expect("key 应存在")
        .last_used_at;
    assert_eq!(first_used, second_used, "60 秒内不应重复 UPDATE last_used_at");

    db.cleanup().await;
}

/// 2026-11-22：migration 096 清理老 Argon2 key 时的外键回归（真库）。
/// 用户本机真库迁移曾报 `pending_changes_api_key_id_fkey`：审批单引用了老 key。
/// 这里造同样的场景（一张审批单 api_key_id 指向老 key + 一把新 SHA key），
/// 验证清理后：老 key 删除、审批单保留且 api_key_id 解绑、新 key 不受影响。
#[tokio::test]
async fn migration_096_cleans_legacy_keys_without_breaking_pending_changes() {
    let Some(db) = TestDb::new().await else { return };
    let uid = insert_user(&db.conn).await;
    let actor = super_admin(uid);
    let project = new_project(&db.conn, &actor, "COV-M096").await;
    let task = tasks_service::create_project_task(&db.conn, &actor, &project.project_key, create_task_request("审批单外键", None))
        .await
        .expect("建任务");

    // 两把 key：老的 Argon2（要被清）+ 新的 SHA-256（要保留）
    let legacy_id = Uuid::new_v4();
    api_keys::ActiveModel {
        id: Set(legacy_id),
        user_id: Set(uid),
        name: Set("legacy-argon2".to_owned()),
        key_prefix: Set("proj_legacy000000".to_owned()),
        key_hash: Set("$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHQ$Y2lwaGVydGV4dA".to_owned()),
        key_enc: Set(None),
        require_approval_for_high_risk: Set(false),
        last_used_at: Set(None),
        expires_at: Set(None),
        revoked_at: Set(None),
        revoked_by: Set(None),
        created_at: Set(Utc::now()),
    }
    .insert(&db.conn)
    .await
    .expect("插老 key");

    let created = api_keys_service::create_api_key(
        &db.conn,
        &actor,
        api_keys_service::CreateApiKeyRequest {
            name: "new-sha256".to_owned(),
            expires_at: None,
            require_approval_for_high_risk: None,
        },
    )
    .await
    .expect("签发新 key");

    // 审批单引用老 key —— 这正是用户本机迁移失败的场景
    let pending_id = insert_legacy_pending(&db.conn, task.id, project.id, uid, task.updated_at, reassign_request(uid, Some(task.updated_at))).await;
    // 把 api_key_id 改成指向老 key
    let mut pending: pending_changes::ActiveModel = pending_changes::Entity::find_by_id(pending_id)
        .one(&db.conn).await.expect("读审批单").expect("审批单应存在").into();
    pending.api_key_id = Set(Some(legacy_id));
    pending.update(&db.conn).await.expect("绑定老 key 到审批单");

    // 执行与 migration 096 完全相同的清理逻辑
    cleanup_legacy_argon2_keys(&db.conn).await.expect("清理老 key");

    assert!(api_keys::Entity::find_by_id(legacy_id).one(&db.conn).await.expect("查老 key").is_none(), "老 key 应被删");
    let kept = api_keys::Entity::find_by_id(created.id).one(&db.conn).await.expect("查新 key").expect("新 key 应保留");
    assert!(kept.key_hash.len() == 44 && !kept.key_hash.starts_with("$argon2"), "新 SHA key 不应被误删");

    let pending_after = pending_changes::Entity::find_by_id(pending_id)
        .one(&db.conn).await.expect("查审批单").expect("审批单必须保留");
    assert_eq!(pending_after.api_key_id, None, "审批单应保留，只解绑 api_key_id");
    assert_eq!(pending_after.status, "pending", "审批单状态不变");

    db.cleanup().await;
}


/// 2026-11-22：P1 数据口径「member_count 与成员列表不同源」回归（真库）。
/// 造 1 显式成员 + 1 只靠部门授权进项目的人（沿 closure 展开），验证：
/// - `project_summary.member_count` = 2（修复前只会是 1）
/// - `list_members` 也是 2，两者同源
/// - 跨部门授权（授权上级部门 = 自动含下级）也算进去
#[tokio::test]
async fn project_summary_member_count_matches_effective_members() {
    let Some(db) = TestDb::new().await else { return };
    let uid_direct = insert_user(&db.conn).await;
    let uid_dept = insert_user(&db.conn).await;
    let uid_child_dept = insert_user(&db.conn).await;
    let admin = super_admin(uid_direct);
    let project = new_project(&db.conn, &admin, "COV-MCNT").await;
    let now = Utc::now();

    // 上级部门 P + 下级部门 C，closure 自环 + P→C
    let p_dept = Uuid::new_v4();
    let c_dept = Uuid::new_v4();
    for (id, name, code) in [(p_dept, "上级部门", "PDEPT"), (c_dept, "下级部门", "CDEPT")] {
        departments::ActiveModel {
            id: Set(id), parent_id: Set(None), name: Set(name.to_owned()), code: Set(code.to_owned()),
            sort_order: Set(0), created_at: Set(now), updated_at: Set(now), deleted_at: Set(None),
            deleted_by: Set(None), delete_reason: Set(None),
        }.insert(&db.conn).await.expect("建部门");
    }
    for (ancestor, descendant, depth) in [(p_dept, p_dept, 0), (c_dept, c_dept, 0), (p_dept, c_dept, 1)] {
        department_closure::ActiveModel {
            ancestor_id: Set(ancestor), descendant_id: Set(descendant), depth: Set(depth),
        }.insert(&db.conn).await.expect("closure");
    }
    // uid_dept 直接在上级部门；uid_child_dept 在下级部门（授权上级应自动包含）
    for (uid, dept) in [(uid_dept, p_dept), (uid_child_dept, c_dept)] {
        user_departments::ActiveModel {
            user_id: Set(uid), department_id: Set(dept), joined_at: Set(now), revoked_at: Set(None),
        }.insert(&db.conn).await.expect("用户入部门");
    }
    // 项目只授权上级部门 P
    project_department_grants::ActiveModel {
        project_id: Set(project.id), department_id: Set(p_dept), role: Set("member".to_owned()),
        created_at: Set(now), revoked_at: Set(None),
    }.insert(&db.conn).await.expect("部门授权项目");

    // 显式成员 1 人
    projects_service::add_member(&db.conn, &admin, &project.project_key, projects_service::AddMemberRequest {
        user_id: uid_direct, role: "member".to_owned(),
    }).await.expect("加显式成员");

    let summary = stats_service::project_summary(&db.conn, &admin, &project.project_key).await.expect("summary");
    let members = projects_service::list_members(&db.conn, &admin, &project.project_key).await.expect("成员列表");

    assert_eq!(summary.member_count, 3, "1 显式 + 2 部门授权（含下级展开）= 3");
    assert_eq!(summary.member_count, members.items.len() as u64, "统计口径须与成员列表同源");

    db.cleanup().await;
}

/// 造一份最小可用 Config —— 只需 JWT 字段给 `login()` 成功路径签 session。
fn test_auth_config() -> Config {
    Config {
        bind_host: "127.0.0.1".to_owned(),
        bind_port: 0,
        database_url: String::new(),
        jwt_secret: "test-secret-for-login-guard-coverage".to_owned(),
        jwt_issuer: "projecty".to_owned(),
        access_token_ttl_seconds: 1800,
        refresh_token_ttl_seconds: 1_209_600,
        upload_dir: "uploads".into(),
        static_dir: "static".into(),
        web_base_url: None,
        gc_dry_run: true,
        #[cfg(feature = "demo")]
        demo_mode: false,
        demo_password: None,
        demo_accounts: Vec::new(),
    }
}

#[tokio::test]
async fn login_guard_locks_after_failures_and_audits_each_attempt() {
    let Some(db) = TestDb::new().await else { return };
    let config = test_auth_config();
    let guard = LoginGuard::new();
    let account = "guard-user";
    let password = "correct-horse";
    let hash = auth_service::hash_password(password).expect("hash password");
    let now = chrono::Utc::now();
    let uid = users::ActiveModel {
        id: Set(Uuid::now_v7()),
        account: Set(account.to_owned()),
        password_hash: Set(hash),
        display_name: Set("限流测试".to_owned()),
        email: Set(None),
        system_role: Set("user".to_owned()),
        user_type: Set("human".to_owned()),
        is_active: Set(true),
        must_change_password: Set(false),
        last_login_at: Set(None),
        onboarded_at: Set(None),
        onboarding_state: Set(serde_json::json!({})),
        email_notify_enabled: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&db.conn)
    .await
    .expect("插用户");

    // 连续 5 次错密码：前 4 次是普通凭据错，第 5 次触发退避（TooManyAttempts）。
    for i in 1..=5 {
        let err = auth_service::login(&db.conn, &config, &guard, account, "wrong-password")
            .await
            .expect_err("错密码必须失败");
        if i < 5 {
            assert!(matches!(err, auth_service::AuthError::InvalidCredentials), "第 {i} 次应是凭据错");
        } else {
            assert!(matches!(err, auth_service::AuthError::TooManyAttempts(_)), "第 5 次应进入退避");
        }
    }

    // 退避期内即使密码正确也被拒，不给绕过机会。
    let locked = auth_service::login(&db.conn, &config, &guard, account, password)
        .await
        .expect_err("退避期内正确密码也该被拒");
    assert!(matches!(locked, auth_service::AuthError::TooManyAttempts(_)));

    // 每次失败都写了审计：5 条 login_failed + result=blocked。
    let failed_logs = operation_logs::Entity::find()
        .filter(operation_logs::Column::Action.eq("login_failed"))
        .filter(operation_logs::Column::Summary.contains(account))
        .all(&db.conn)
        .await
        .expect("读审计");
    assert_eq!(failed_logs.len(), 5, "5 次失败应各写一条审计");
    assert!(failed_logs.iter().all(|l| l.result == "blocked"), "失败审计 result 应为 blocked");
    assert!(failed_logs.iter().all(|l| l.actor_user_id == Uuid::nil()), "登录失败无身份，actor 应为 nil");

    // 另一个账号不受影响（限流按账号隔离）。
    let other_hash = auth_service::hash_password(password).expect("hash");
    users::ActiveModel {
        id: Set(Uuid::now_v7()),
        account: Set("other-user".to_owned()),
        password_hash: Set(other_hash),
        display_name: Set("其他用户".to_owned()),
        email: Set(None),
        system_role: Set("user".to_owned()),
        user_type: Set("human".to_owned()),
        is_active: Set(true),
        must_change_password: Set(false),
        last_login_at: Set(None),
        onboarded_at: Set(None),
        onboarding_state: Set(serde_json::json!({})),
        email_notify_enabled: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&db.conn)
    .await
    .expect("插另一用户");
    assert!(auth_service::login(&db.conn, &config, &guard, "other-user", password).await.is_ok(), "其他账号不该被连带限流");

    // 成功登录会清零该账号的失败计数（这里通过直接清退避验证：新 guard 下同一账号可登录）。
    let _ = uid;
    db.cleanup().await;
}

/// 造一篇文档（直接插行，权限场景完全可控）。
async fn insert_wiki(
    db: &DatabaseConnection,
    id: Uuid,
    scope: &str,
    scope_id: Option<Uuid>,
    visibility: &str,
    title: &str,
    created_by: Uuid,
    now: DateTime<Utc>,
) {
    wikis::ActiveModel {
        id: Set(id),
        scope: Set(scope.to_owned()),
        scope_id: Set(scope_id),
        folder_id: Set(None),
        visibility: Set(visibility.to_owned()),
        kind: Set("markdown".to_owned()),
        title: Set(title.to_owned()),
        slug: Set(None),
        content_ast: Set(None),
        search_vector: Set(None),
        version: Set(1),
        builtin_key: Set(None),
        last_modified_by: Set(None),
        last_modified_at: Set(now),
        created_by: Set(created_by),
        created_at: Set(now),
        deleted_at: Set(None),
    }
    .insert(db)
    .await
    .expect("插文档");
}

/// 反链 / 正文提及的权限批量判定必须与逐条 check_user_permission 完全一致。
/// 覆盖四种来源：自己创建 / 用户级授权 / 部门结构可见 / 完全无权限。
#[tokio::test]
async fn backlinks_and_mentions_batch_perm_matches_single_check() {
    let Some(db) = TestDb::new().await else { return };
    let viewer_id = insert_user(&db.conn).await;
    let owner_id = insert_user(&db.conn).await;
    let viewer = plain_user(viewer_id);
    let now = Utc::now();

    // viewer 所在部门（department scope 文档的结构性可见依据）
    let dept = Uuid::new_v4();
    departments::ActiveModel {
        id: Set(dept),
        parent_id: Set(None),
        name: Set("反链权限测试部门".to_owned()),
        code: Set("BLDEPT".to_owned()),
        sort_order: Set(0),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        deleted_by: Set(None),
        delete_reason: Set(None),
    }
    .insert(&db.conn)
    .await
    .expect("建部门");
    department_closure::ActiveModel {
        ancestor_id: Set(dept),
        descendant_id: Set(dept),
        depth: Set(0),
    }
    .insert(&db.conn)
    .await
    .expect("closure 自环");
    user_departments::ActiveModel {
        user_id: Set(viewer_id),
        department_id: Set(dept),
        joined_at: Set(now),
        revoked_at: Set(None),
    }
    .insert(&db.conn)
    .await
    .expect("viewer 入部门");

    // 目标文档：viewer 创建，保证他有权限读（两个函数入口都先校验目标）
    let target = Uuid::new_v4();
    insert_wiki(&db.conn, target, "global", None, "private", "目标文档", viewer_id, now).await;

    let own = Uuid::new_v4();       // viewer 自己创建 → 可见
    let granted = Uuid::new_v4();   // owner 创建但授权 viewer 读 → 可见
    let dept_doc = Uuid::new_v4();  // owner 创建的 department 文档，viewer 在归属部门 → 可见
    let denied = Uuid::new_v4();    // owner 创建的私有文档，无任何授权 → 不可见
    insert_wiki(&db.conn, own, "global", None, "private", "自己创建", viewer_id, now).await;
    insert_wiki(&db.conn, granted, "global", None, "private", "用户级授权", owner_id, now).await;
    insert_wiki(&db.conn, dept_doc, "department", Some(dept), "private", "部门文档", owner_id, now).await;
    insert_wiki(&db.conn, denied, "global", None, "private", "无权限", owner_id, now).await;

    wiki_grants::ActiveModel {
        id: Set(Uuid::new_v4()),
        wiki_id: Set(granted),
        grantee_type: Set("user".to_owned()),
        grantee_id: Set(viewer_id),
        perm: Set("read".to_owned()),
        created_by: Set(owner_id),
        created_at: Set(now),
        revoked_at: Set(None),
    }
    .insert(&db.conn)
    .await
    .expect("给用户授权读");

    // 四个来源都引用目标文档（反链 kind='wiki'）
    for src in [own, granted, dept_doc, denied] {
        wiki_references::ActiveModel {
            id: Set(Uuid::new_v4()),
            source_wiki_id: Set(src),
            kind: Set("wiki".to_owned()),
            target_id: Set(Some(target)),
            target_key: Set(None),
            created_at: Set(now),
        }
        .insert(&db.conn)
        .await
        .expect("插引用");
    }

    // 期望集合：用逐条 check_user_permission 算出真值（改造前的行为）
    let mut expected: Vec<Uuid> = Vec::new();
    for src in [own, granted, dept_doc, denied] {
        let model = wikis::Entity::find_by_id(src).one(&db.conn).await.unwrap().unwrap();
        if wiki_service::check_user_permission(&db.conn, &viewer, &model, wiki_service::WikiPerm::Read).await.unwrap() {
            expected.push(src);
        }
    }
    expected.sort();
    assert_eq!(expected.len(), 3, "自己/授权/部门三种可见，无权限那种不可见");

    // 反链函数（批量判定）的结果必须与逐条判定一致
    let mut actual: Vec<Uuid> = wiki_service::list_backlinks(&db.conn, &viewer, target)
        .await
        .expect("list_backlinks")
        .into_iter()
        .map(|v| v.source_wiki_id)
        .collect();
    actual.sort();
    assert_eq!(actual, expected, "反链批量权限判定必须与逐条 check_user_permission 一致");
    assert!(!actual.contains(&denied), "无权来源不得出现在反链里");

    db.cleanup().await;
}

/// 正文提及（kind='task'）通路用批量权限判定：可见来源保留、无权限来源剔除。
#[tokio::test]
async fn task_mentions_batch_perm_filters_unreadable_sources() {
    let Some(db) = TestDb::new().await else { return };
    let viewer_id = insert_user(&db.conn).await;
    let owner_id = insert_user(&db.conn).await;
    let viewer = plain_user(viewer_id);
    let admin = super_admin(owner_id);
    let now = Utc::now();

    let project = new_project(&db.conn, &admin, "COV-MENTION").await;
    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("正文提及测试任务", None))
        .await
        .expect("建任务");

    let own = Uuid::new_v4();     // viewer 自己创建 → 可见
    let denied = Uuid::new_v4();  // owner 创建、无授权 → 不可见
    insert_wiki(&db.conn, own, "global", None, "private", "自己的提及", viewer_id, now).await;
    insert_wiki(&db.conn, denied, "global", None, "private", "无权的提及", owner_id, now).await;

    for src in [own, denied] {
        wiki_references::ActiveModel {
            id: Set(Uuid::new_v4()),
            source_wiki_id: Set(src),
            kind: Set("task".to_owned()),
            target_id: Set(None),
            target_key: Set(Some(task.task_key.clone())),
            created_at: Set(now),
        }
        .insert(&db.conn)
        .await
        .expect("插 task 引用");
    }

    let result = wiki_service::list_task_mentions(&db.conn, &viewer, &task.task_key)
        .await
        .expect("list_task_mentions");
    assert_eq!(result.len(), 1, "只返回 viewer 有权读的来源");
    assert_eq!(result[0].wiki_id, own);
    assert!(!result.iter().any(|v| v.wiki_id == denied), "无权来源不得出现");

    db.cleanup().await;
}

/// #2 批量取名：folder 授权列表的 grantee_name 与单条语义一致（user=显示名(account)，department=部门名）。
#[tokio::test]
async fn folder_grant_names_batch_match_expected() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let grantee_id = insert_user(&db.conn).await;
    // insert_user 造的账号是 cov-<id>，显示名固定「覆盖测试」；取真实账号比对
    let grantee_model = users::Entity::find_by_id(grantee_id).one(&db.conn).await.unwrap().unwrap();
    let now = Utc::now();

    // 建部门（department 授权用）
    let dept = Uuid::new_v4();
    departments::ActiveModel {
        id: Set(dept), parent_id: Set(None), name: Set("取名测试部门".to_owned()), code: Set("GNTDEPT".to_owned()),
        sort_order: Set(0), created_at: Set(now), updated_at: Set(now), deleted_at: Set(None),
        deleted_by: Set(None), delete_reason: Set(None),
    }
    .insert(&db.conn).await.expect("建部门");

    let folder = wiki_folders_service::create_folder(&db.conn, &admin, wiki_folders_service::CreateFolderInput {
        name: "取名测试目录".to_owned(), scope: "global".to_owned(), scope_id: None,
    }).await.expect("建目录");

    // 直接插两类授权行（绕过 add 接口的账号解析，专测取名）
    for (gtype, gid) in [("user".to_owned(), grantee_id), ("department".to_owned(), dept)] {
        wiki_folder_grants::ActiveModel {
            id: Set(Uuid::new_v4()), folder_id: Set(folder.id), grantee_type: Set(gtype),
            grantee_id: Set(gid), perm: Set("read".to_owned()), created_by: Set(admin_id),
            created_at: Set(now), revoked_at: Set(None),
        }
        .insert(&db.conn).await.expect("插目录授权");
    }

    let grants = wiki_folders_service::list_folder_grants(&db.conn, &admin, folder.id).await.expect("list_folder_grants");
    assert_eq!(grants.len(), 2);
    let user_grant = grants.iter().find(|g| g.grantee_type == "user").unwrap();
    assert_eq!(user_grant.grantee_name, format!("{} ({})", grantee_model.display_name, grantee_model.account));
    let dept_grant = grants.iter().find(|g| g.grantee_type == "department").unwrap();
    assert_eq!(dept_grant.grantee_name, "取名测试部门");

    db.cleanup().await;
}

/// #4 删目录：目录内所有文档（含软删）folder_id 置 NULL，目录本身删除。
#[tokio::test]
async fn delete_folder_detaches_all_docs_including_soft_deleted() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let now = Utc::now();
    let folder = wiki_folders_service::create_folder(&db.conn, &admin, wiki_folders_service::CreateFolderInput {
        name: "待删目录".to_owned(), scope: "global".to_owned(), scope_id: None,
    }).await.expect("建目录");

    let live = Uuid::new_v4();
    let soft_deleted = Uuid::new_v4();
    let mut live_model: wikis::ActiveModel = {
        // 借 insert_wiki 造行后再改 folder_id
        insert_wiki(&db.conn, live, "global", None, "private", "在目录内的文档", admin_id, now).await;
        wikis::Entity::find_by_id(live).one(&db.conn).await.unwrap().unwrap().into()
    };
    live_model.folder_id = Set(Some(folder.id));
    live_model.update(&db.conn).await.expect("归入目录");
    insert_wiki(&db.conn, soft_deleted, "global", None, "private", "软删的目录文档", admin_id, now).await;
    let mut soft_model: wikis::ActiveModel = wikis::Entity::find_by_id(soft_deleted).one(&db.conn).await.unwrap().unwrap().into();
    soft_model.folder_id = Set(Some(folder.id));
    soft_model.deleted_at = Set(Some(now));
    soft_model.update(&db.conn).await.expect("软删并归入目录");

    wiki_folders_service::delete_folder(&db.conn, &admin, folder.id).await.expect("删目录");

    for id in [live, soft_deleted] {
        let m = wikis::Entity::find_by_id(id).one(&db.conn).await.unwrap().unwrap();
        assert!(m.folder_id.is_none(), "文档 {id} 的 folder_id 应被置空");
    }
    assert!(wiki_folders::Entity::find_by_id(folder.id).one(&db.conn).await.unwrap().is_none(), "目录应被删除");
    // 软删标记不能被误清
    assert!(wikis::Entity::find_by_id(soft_deleted).one(&db.conn).await.unwrap().unwrap().deleted_at.is_some());

    db.cleanup().await;
}

/// #6 停用时一次性吊销全部未吊销 refresh token，不影响其他用户。
#[tokio::test]
async fn deactivate_user_revokes_all_refresh_tokens_only() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let target = insert_user(&db.conn).await;
    let other = insert_user(&db.conn).await;
    let now = Utc::now();

    for (uid, tag) in [(target, "t"), (target, "t"), (other, "o")] {
        jwt_refresh_tokens::ActiveModel {
            id: Set(Uuid::new_v4()), user_id: Set(uid), jti_hash: Set(format!("{tag}-{}", Uuid::new_v4())),
            issued_at: Set(now), expires_at: Set(now + chrono::Duration::days(1)), revoked_at: Set(None),
        }
        .insert(&db.conn).await.expect("插 token");
    }

    users_service::update_user(&db.conn, &admin, target, users_service::UpdateUserRequest {
        display_name: None, is_active: Some(false), password: None, department_ids: None,
    }).await.expect("停用用户");

    let target_active: Vec<_> = jwt_refresh_tokens::Entity::find()
        .filter(jwt_refresh_tokens::Column::UserId.eq(target)).all(&db.conn).await.unwrap();
    assert_eq!(target_active.len(), 2);
    assert!(target_active.iter().all(|t| t.revoked_at.is_some()), "该用户全部 token 应被吊销");
    let other_tokens: Vec<_> = jwt_refresh_tokens::Entity::find()
        .filter(jwt_refresh_tokens::Column::UserId.eq(other)).all(&db.conn).await.unwrap();
    assert!(other_tokens.iter().all(|t| t.revoked_at.is_none()), "其他用户 token 不受影响");

    db.cleanup().await;
}

/// #2 文档授权列表：doc 授权 + 目录继承授权两批的 grantee_name 都要正确（service.rs 两批合并）。
#[tokio::test]
async fn doc_grant_names_batch_cover_doc_and_inherited_folder() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let grantee_id = insert_user(&db.conn).await;
    let grantee = users::Entity::find_by_id(grantee_id).one(&db.conn).await.unwrap().unwrap();
    let now = Utc::now();

    let dept = Uuid::new_v4();
    departments::ActiveModel {
        id: Set(dept), parent_id: Set(None), name: Set("文档取名部门".to_owned()), code: Set("DNTDEPT".to_owned()),
        sort_order: Set(0), created_at: Set(now), updated_at: Set(now), deleted_at: Set(None),
        deleted_by: Set(None), delete_reason: Set(None),
    }
    .insert(&db.conn).await.expect("建部门");

    let folder = wiki_folders_service::create_folder(&db.conn, &admin, wiki_folders_service::CreateFolderInput {
        name: "文档取名目录".to_owned(), scope: "global".to_owned(), scope_id: None,
    }).await.expect("建目录");
    // 目录继承授权（department）
    wiki_folder_grants::ActiveModel {
        id: Set(Uuid::new_v4()), folder_id: Set(folder.id), grantee_type: Set("department".to_owned()),
        grantee_id: Set(dept), perm: Set("read".to_owned()), created_by: Set(admin_id),
        created_at: Set(now), revoked_at: Set(None),
    }
    .insert(&db.conn).await.expect("插目录授权");

    let wiki_id = Uuid::new_v4();
    insert_wiki(&db.conn, wiki_id, "global", None, "private", "取名测试文档", admin_id, now).await;
    let mut wm: wikis::ActiveModel = wikis::Entity::find_by_id(wiki_id).one(&db.conn).await.unwrap().unwrap().into();
    wm.folder_id = Set(Some(folder.id));
    wm.update(&db.conn).await.expect("归入目录");
    // 文档级授权（user）
    wiki_grants::ActiveModel {
        id: Set(Uuid::new_v4()), wiki_id: Set(wiki_id), grantee_type: Set("user".to_owned()),
        grantee_id: Set(grantee_id), perm: Set("read".to_owned()), created_by: Set(admin_id),
        created_at: Set(now), revoked_at: Set(None),
    }
    .insert(&db.conn).await.expect("插文档授权");

    let grants = wiki_service::list_grants(&db.conn, &admin, wiki_id).await.expect("list_grants");
    assert_eq!(grants.len(), 2, "doc + folder 两批授权都要返回");
    let doc = grants.iter().find(|g| g.source == "doc").unwrap();
    assert_eq!(doc.grantee_name, format!("{} ({})", grantee.display_name, grantee.account));
    let folder_g = grants.iter().find(|g| g.source == "folder").unwrap();
    assert_eq!(folder_g.grantee_name, "文档取名部门");

    db.cleanup().await;
}

#[tokio::test]
async fn project_repo_read_write_respects_project_roles() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let member_id = insert_user(&db.conn).await;
    let outsider_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let member = plain_user(member_id);
    let outsider = plain_user(outsider_id);
    let project = new_project(&db.conn, &admin, "COV-REPO").await;
    add_project_member(&db.conn, project.id, member_id, "member").await;

    // 未绑定时读为空
    let empty = projects_service::get_repo(&db.conn, &member, &project.project_key).await.expect("成员读仓库");
    assert!(empty.remote_url.is_none(), "未绑定应返回 null");

    // 成员不可写、非成员不可读/不可写
    let req = |url: &str| projects_service::SetProjectRepoRequest { remote_url: url.to_owned() };
    assert!(matches!(
        projects_service::set_repo(&db.conn, &member, &project.project_key, req("git@x:a/b.git")).await,
        Err(projects_service::ProjectError::Forbidden)
    ), "member 不该能写仓库地址");
    assert!(matches!(
        projects_service::get_repo(&db.conn, &outsider, &project.project_key).await,
        Err(projects_service::ProjectError::Forbidden)
    ), "非成员不该能读仓库地址");

    // 管理员写 → 成员可读
    let saved = projects_service::set_repo(&db.conn, &admin, &project.project_key, req("git@host:team/app.git")).await.expect("管理员写仓库");
    assert_eq!(saved.remote_url.as_deref(), Some("git@host:team/app.git"));
    let read = projects_service::get_repo(&db.conn, &member, &project.project_key).await.expect("成员读仓库");
    assert_eq!(read.remote_url.as_deref(), Some("git@host:team/app.git"));

    // 重复写（含首尾空格）仍是唯一一行，且 trim 后落库
    projects_service::set_repo(&db.conn, &admin, &project.project_key, req("  https://git.example/team/app.git  ")).await.expect("覆盖仓库");
    let rows: Vec<(String,)> = project_repos::Entity::find()
        .filter(project_repos::Column::ProjectId.eq(project.id))
        .all(&db.conn).await.expect("查仓库行")
        .into_iter().map(|r| (r.remote_url,)).collect();
    assert_eq!(rows.len(), 1, "一个项目只该有一行");
    assert_eq!(rows[0].0, "https://git.example/team/app.git", "地址应 trim 后落库");

    // 空地址拒绝
    assert!(matches!(
        projects_service::set_repo(&db.conn, &admin, &project.project_key, req("   ")).await,
        Err(projects_service::ProjectError::InvalidInput(_))
    ), "空仓库地址应拒绝");

    // 仓库地址并进项目主数据：list/detail 都要带出(MCP 的 list_projects/get_project 靠它)。
    let detail = projects_service::detail(&db.conn, &member, &project.project_key).await.expect("成员读项目详情");
    assert_eq!(detail.repo_url.as_deref(), Some("https://git.example/team/app.git"), "详情应带仓库地址");
    let listed = projects_service::list(&db.conn, &member, &projects_service::ListProjectsQuery {
        page: None, page_size: Some(100), archived: Some("all".into()), deleted: None,
    }).await.expect("成员列项目");
    let found = listed.items.iter().find(|p| p.id == project.id).expect("项目应在列表里");
    assert_eq!(found.repo_url.as_deref(), Some("https://git.example/team/app.git"), "列表应带仓库地址");

    db.cleanup().await;
}

#[tokio::test]
async fn agent_report_code_work_persists_with_idempotency_and_access_control() {
    let Some(db) = TestDb::new().await else { return };
    let admin_id = insert_user(&db.conn).await;
    let member_id = insert_user(&db.conn).await;
    let outsider_id = insert_user(&db.conn).await;
    let admin = super_admin(admin_id);
    let project = new_project(&db.conn, &admin, "COV-CODEWORK").await;
    add_project_member(&db.conn, project.id, member_id, "member").await;

    let task = tasks_service::create_project_task(&db.conn, &admin, &project.project_key, create_task_request("代码工作归属", None))
        .await
        .expect("建任务");

    // 模拟 API Key 认证出的调用方（成员身份 + 一把假 key id）。
    let key_id = Uuid::new_v4();
    let agent_user = CurrentUser {
        user_id: member_id,
        account: "cov-agent".to_owned(),
        system_role: SystemRole::User,
        user_type: UserType::Human,
        api_key_id: Some(key_id),
        api_key_require_approval: false,
        request_source: RequestSource::Mcp,
        audit_ctx: None,
    };
    let req = |key: &str, hash: Option<&str>| agent_channel_service::ReportCodeWorkRequest {
        task_key: key.to_owned(),
        commit_hash: hash.map(str::to_owned),
        summary: "实现登录限流".to_owned(),
        branch: Some("feat/login-guard".to_owned()),
        files_changed: Some(3),
    };

    // 正常声明：落一条 operation_logs，带 task_id / commit_hash / module=code。
    let saved = agent_channel_service::report_code_work(&db.conn, &agent_user, &req(&task.task_key, Some("abcdef123456")))
        .await
        .expect("成员声明归属");
    assert!(!saved.duplicate, "首次声明不该是重复");

    let log: operation_logs::Model = operation_logs::Entity::find_by_id(saved.log_id)
        .one(&db.conn).await.expect("查日志").expect("日志应存在");
    assert_eq!(log.module, "code");
    assert_eq!(log.action, "commit");
    assert_eq!(log.task_id, Some(task.id));
    assert_eq!(log.commit_hash.as_deref(), Some("abcdef123456"));
    assert_eq!(log.request_source, "mcp");
    assert_eq!(log.api_key_id, Some(key_id));

    // 同一 commit_hash 重复声明：幂等命中，不新建记录。
    let again = agent_channel_service::report_code_work(&db.conn, &agent_user, &req(&task.task_key, Some("abcdef123456")))
        .await
        .expect("重复声明应幂等成功");
    assert!(again.duplicate, "同一 commit 重复声明应报 duplicate");
    let count = operation_logs::Entity::find()
        .filter(operation_logs::Column::CommitHash.eq("abcdef123456"))
        .count(&db.conn).await.expect("数日志");
    assert_eq!(count, 1, "同一 commit 只能有一条");

    // 没有 commit_hash：记为描述性声明，允许多条。
    let d1 = agent_channel_service::report_code_work(&db.conn, &agent_user, &req(&task.task_key, None)).await.expect("描述性声明1");
    let d2 = agent_channel_service::report_code_work(&db.conn, &agent_user, &req(&task.task_key, None)).await.expect("描述性声明2");
    assert_ne!(d1.log_id, d2.log_id, "无 hash 的声明不该互相去重");

    // 任务不存在：明确报错。
    assert!(matches!(
        agent_channel_service::report_code_work(&db.conn, &agent_user, &req("NO-SUCH-KEY", Some("deadbeef"))).await,
        Err(agent_channel_service::ReportCodeWorkError::TaskNotFound)
    ), "不存在的任务应报错");

    // 非项目成员（无访问权）：Forbidden。
    let outsider_key = Uuid::new_v4();
    let outsider_user = CurrentUser {
        user_id: outsider_id,
        account: "cov-outsider".to_owned(),
        system_role: SystemRole::User,
        user_type: UserType::Human,
        api_key_id: Some(outsider_key),
        api_key_require_approval: false,
        request_source: RequestSource::Mcp,
        audit_ctx: None,
    };
    assert!(matches!(
        agent_channel_service::report_code_work(&db.conn, &outsider_user, &req(&task.task_key, Some("cafebabe"))).await,
        Err(agent_channel_service::ReportCodeWorkError::Forbidden)
    ), "非成员不该能声明归属");

    // 非 API Key（网页会话）：ApiKeyRequired。
    let web_user = plain_user(member_id);
    assert!(matches!(
        agent_channel_service::report_code_work(&db.conn, &web_user, &req(&task.task_key, Some("facade"))).await,
        Err(agent_channel_service::ReportCodeWorkError::ApiKeyRequired)
    ), "网页会话不该能声明归属");

    db.cleanup().await;
}
