# 06 - 后端 API 与数据访问设计

> **文档状态**：Draft 0.4  
> **上级文档**：[00-项目管理服务设计文档索引](./00-项目管理服务设计文档.md)

---

## 1. 推荐工程结构

```text
projecty/
├── backend/
│   ├── Cargo.toml
│   ├── src/
│   │   ├── main.rs
│   │   ├── app.rs
│   │   ├── config.rs
│   │   ├── state.rs
│   │   ├── http/
│   │   │   ├── routes.rs
│   │   │   ├── middleware.rs
│   │   │   ├── extractors.rs
│   │   │   └── error.rs
│   │   ├── domain/              领域类型与不变式
│   │   ├── application/         用例编排与权限策略
│   │   ├── infrastructure/      SeaORM 连接与基础设施适配
│   │   └── modules/             按业务领域组织的 HTTP 模块
│   │       ├── auth/
│   │       ├── departments/
│   │       ├── projects/
│   │       ├── tasks/
│   │       ├── milestones/
│   │       ├── comments/
│   │       └── audit/
│   ├── entity/                  SeaORM Entity 定义
│   └── migrations/              SeaORM migrations 包
│       ├── Cargo.toml
│       └── src/
│           ├── lib.rs           Migrator 注册入口，不是业务模块
│           ├── main.rs           SeaORM CLI 入口
│           └── m202...rs         每个版本一个迁移文件
├── frontend/
│   ├── src/routes/
│   ├── src/lib/
│   └── svelte.config.js
├── deploy/docker/
├── docs/
└── Cargo.toml
```

不要让 Axum handler 直接拼接复杂查询、修改多个表并决定权限。handler 只做 HTTP 适配，业务放 application service。业务模块不拆成独立 Rust crate，统一收拢在 `backend/src` 内，通过模块边界保持可测试性。

---

## 2. Axum 请求链路

```text
HTTP request
  -> tracing/request-id middleware
  -> jwt/auth middleware
  -> route handler
  -> application use case
  -> authorization policy
  -> repository / SeaORM
  -> PostgreSQL
  -> response DTO
```

`AppState` 示例：

```rust
#[derive(Clone)]
pub struct AppState {
    pub db: DatabaseConnection,
    pub config: Arc<AppConfig>,
    pub jwt_service: Arc<JwtService>,
    pub authorization: Arc<AuthorizationService>,
}
```

---

## 3. SeaORM 使用原则

- migrations 是数据库 schema 的权威变更记录。
- entity 与 migration 同步。
- 复杂查询封装在 repository/query object 中。
- 更新任务、状态、编号、逻辑删除、操作日志时明确事务边界。
- 批量列表必须有明确排序和分页。
- 默认禁止无上限 `.all()` 读取大表。
- 返回 API DTO，不直接把 SeaORM model 当公开接口契约。

---

## 4. API 响应格式

成功：

```json
{
  "data": {},
  "meta": {
    "request_id": "req_..."
  }
}
```

错误：

```json
{
  "error": {
    "code": "TASK_VERSION_CONFLICT",
    "message": "任务已被其他用户更新",
    "fields": {},
    "request_id": "req_..."
  }
}
```

---

## 5. API 版本策略

### 5.1 版本化方式

URL 路径版本化，与业务路径解耦：

```text
GET    /api/v1/projects/{key}
GET    /api/v2/projects/{key}   ← 未来有破坏性变更时新增
GET    /healthz                   ← 健康检查不带版本号，永远稳定
```

Router 层预留多版本并存：

```rust
pub fn api_router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(healthz))
        .nest("/api/v1", v1_routes())
        // .nest("/api/v2", v2_routes())  ← 需要时启用
}
```

### 5.2 什么情况下升版本

| 变更类型 | 升版本 | 示例 |
|---|---|---|
| 响应**新增字段** | ❌ | `GET /tasks/{key}` 加 `updated_at` —— 老客户端忽略新字段 |
| 请求**新增可选参数** | ❌ | `POST /tasks` 加 `tags?: []` —— 不传即为 null |
| 响应**新增枚举值** | ❌ | `priority` 加 `critical` —— 老客户端 default 分支兜底 |
| 响应**删除字段** | ✅ | 去掉 `task.reporter_email` |
| 响应**修改字段类型** | ✅ | `priority: "high"` → `priority: { level: 2 }` |
| 请求**新增必填参数** | ✅ | `POST /tasks` 强制要求 `project_type` |
| 请求**删除参数** | ✅ | 去掉 `POST /tasks` 的 `assignee_name`（原本可选） |
| 响应格式整体变化 | ✅ | `{ data, meta }` → `{ items, total }` |
| HTTP 方法变化 | ✅ | `PUT` → `PATCH` |
| 路径变化 | ✅ | `/tasks/{key}` → `/projects/{key}/tasks/{id}` |

简单说：**老客户端不做任何修改还能正确跑，就不升版本；否则升。**

### 5.3 v1 → v2 的共存方式

破坏性变更时，v1 和 v2 在同一进程内并存。两种实现策略，按变更幅度选择：

**策略 A：共用 Service，Handler 按版本返回不同 DTO**（推荐，80% 场景够用）

```rust
// routes.rs
.route("/tasks/{key}", get(v1_tasks::detail).get(v2_tasks::detail))
```

```rust
// 或者一个 handler 内部做版本分发
async fn get_task(Path((version, key)): Path<(String, String)>) -> Result<Json<Value>> {
    let task = service::get_task(&key).await?;
    match version.as_str() {
        "v1" => Ok(Json(v1_dto::TaskResponse::from(task).into())),
        "v2" => Ok(Json(v2_dto::TaskResponse::from(task).into())),
        _ => Err(AppError::not_found("unsupported API version")),
    }
}
```

Service 层和 Entity 层只维护一份——它们是领域模型，不属于 API 版本。

**策略 B：彻底分离 Router 和 Handler**（适合 v2 变动巨大，例如 GraphQL 转 REST）

```rust
fn v1_routes() -> Router<AppState> { /* ... */ }
fn v2_routes() -> Router<AppState> { /* 全新 */ }
```

### 5.4 废弃周期

| 阶段 | 条件 | 行为 |
|---|---|---|
| 活跃 | v2 发布后 0 ~ 6 个月 | v1 继续修复 bug，不加新功能 |
| 维护 | v2 发布后 6 ~ 12 个月 | 只修安全和数据问题 |
| 废弃 | v2 发布 12 个月后 | 返回 `410 Gone`，响应头带 `Sunset`，保留路由至少 3 个月再删除 |

MCP Adapter 层在 v1 废弃后同步升级 tool 实现，不支持同时使用两个 API 版本。

---

## 6. 核心 API

```text
POST   /api/v1/auth/login
POST   /api/v1/auth/refresh
POST   /api/v1/auth/logout
GET    /api/v1/me
PATCH  /api/v1/me/password

GET    /api/v1/departments
POST   /api/v1/departments
PATCH  /api/v1/departments/{department_id}
POST   /api/v1/departments/{department_id}/delete
GET    /api/v1/departments/{department_id}/projects

GET    /api/v1/projects
POST   /api/v1/projects
GET    /api/v1/projects/{project_key}
PATCH  /api/v1/projects/{project_key}
POST   /api/v1/projects/{project_key}/archive
POST   /api/v1/projects/{project_key}/restore
POST   /api/v1/projects/{project_key}/delete

GET    /api/v1/projects/{project_key}/members
POST   /api/v1/projects/{project_key}/members
PATCH  /api/v1/projects/{project_key}/members/{user_id}
POST   /api/v1/projects/{project_key}/members/{user_id}/revoke
GET    /api/v1/projects/{project_key}/department-grants
POST   /api/v1/projects/{project_key}/department-grants
POST   /api/v1/projects/{project_key}/department-grants/{department_id}/revoke

GET    /api/v1/projects/{project_key}/tasks
POST   /api/v1/projects/{project_key}/tasks
GET    /api/v1/tasks/{task_key}
PATCH  /api/v1/tasks/{task_key}
POST   /api/v1/tasks/{task_key}/transition
POST   /api/v1/tasks/{task_key}/delete
POST   /api/v1/tasks/{task_key}/restore
GET    /api/v1/tasks/{task_key}/subtasks
POST   /api/v1/tasks/{task_key}/subtasks

GET    /api/v1/projects/{project_key}/statuses
PATCH  /api/v1/projects/{project_key}/statuses/order
GET    /api/v1/projects/{project_key}/milestones
POST   /api/v1/projects/{project_key}/milestones
PATCH  /api/v1/milestones/{id}
POST   /api/v1/milestones/{id}/delete

GET    /api/v1/tasks/{task_key}/comments
POST   /api/v1/tasks/{task_key}/comments
POST   /api/v1/comments/{id}/delete

GET    /api/v1/projects/{project_key}/logs
GET    /api/v1/projects/{project_key}/logs/export
GET    /api/v1/tasks/{task_key}/logs
GET    /api/v1/tasks/{task_key}/logs/export
GET    /api/v1/admin/operation-logs/export

GET    /api/v1/search?q=...
```

说明：

- 所有 `delete/revoke/archive` 接口都是逻辑删除或状态变更，不物理删除。
- 资源解析先锁定项目，再计算当前用户对该项目的有效角色。
- 禁止“先按 task key 全局查到记录并返回内容，再补做权限判断”。

---

## 7. 分页与索引

列表接口统一支持：

```text
page_size
cursor
sort
filter
```

高频索引建议：

```text
department_closure (descendant_id, ancestor_id)
user_departments (department_id, user_id) where revoked_at is null
projects (owner_department_id, status, updated_at desc) where deleted_at is null
project_members (user_id, project_id, role) where revoked_at is null
project_department_grants (department_id, project_id, role) where revoked_at is null
tasks (project_id, deleted_at, status_id, position)
tasks (project_id, parent_task_id, position) where deleted_at is null
tasks (project_id, assignee_id, due_date) where deleted_at is null
tasks (project_id, number)
tasks (project_id, updated_at desc) where deleted_at is null
milestones (project_id, due_date) where deleted_at is null
operation_logs (project_id, created_at desc)
operation_logs (task_id, created_at desc) where task_id is not null
```

索引需要通过真实查询计划校验，不为了“看起来完整”给每个字段都建索引。

---

## 8. 百万任务处理策略

1. 看板按项目和状态列分页，例如每列先取 50 条。
2. 列表使用 cursor/keyset pagination，避免深分页 `offset 900000`。
3. 默认查询只返回 `deleted_at is null` 的任务。
4. 已删除任务进入单独回收站视图。
5. “我的任务”使用 `assignee_id + due_date/updated_at` 索引。
6. 项目概览统计可维护 counter 表或异步刷新。
7. 每个高频列表接口必须有固定排序，例如 `(updated_at desc, id desc)` 或 `(position, id)`。
8. 阶段 0 准备 1,000,000 条任务种子数据，验证项目列表、看板首屏、任务列表、任务详情、日志查询和日志导出的实际耗时。

---

## 9. 当前实现状态（2026-09-30）

已实现的后端业务模块：

- `auth`：本地账号密码、Argon2、Access/Refresh JWT、刷新、登出和修改密码。
- `departments`：部门树创建、列表、修改、逻辑删除，以及基于闭包表的父部门向下查看子部门。
- `projects`：项目列表、创建、详情、修改、归档、恢复、逻辑删除、成员管理和部门授权。
- `tasks`：任务/子任务分页、创建、更新、状态流转、逻辑删除、恢复和子任务列表。
- `audit`：项目/任务日志查询和不脱敏 CSV 导出。

所有业务代码仍位于 `backend/src`，没有把业务模块拆成独立 Rust crate；`backend/entity` 和 `backend/migrations` 仅承担 SeaORM Entity 与版本化迁移职责。前端位于独立的 `frontend/`，Docker Compose 负责组合启动前端 Node SSR 服务、Rust API 服务和 PostgreSQL；前端与后端使用独立端口通信，不引入 Nginx。

当前分页接口仍以 `page/page_size` 为主，任务规模达到百万级后，项目任务列表和日志列表应继续演进为 cursor/keyset pagination，并用真实 PostgreSQL `EXPLAIN (ANALYZE, BUFFERS)` 验证索引策略。
