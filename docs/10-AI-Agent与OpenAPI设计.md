# 10 — AI Agent 与 Open API 设计

> **文档状态**：Draft 0.1  
> **上级文档**：[00-项目管理服务设计文档索引](./00-项目管理服务设计文档.md)  
> **依赖**：[02-组织部门与权限设计](./02-组织部门与权限设计.md)、[05-认证与安全设计](./05-认证与安全设计.md)、[06-后端 API 与数据访问设计](./06-后端API与数据访问设计.md)

---

## 1. 设计目标

让 AI Agent 能够使用人类账号**能做的所有业务操作**——创建项目、创建任务、流转任务、创建子任务、评论、分配负责人、加标签、加依赖、搜索任务、查看日志。

一个核心约束：**AI 身份 = 一个 users 表中的账号**。它和人类账号共享同一套 RBAC、同一个 `operation_logs` 审计表、同一套业务规则（两层任务、逻辑删除、评审人才能关闭任务等）。系统不区分调用方是人类还是 AI，权限判断结果完全一致。


### 与 01 文档"明确不做"清单的关系

[01-产品边界与总体决策](./01-产品边界与总体决策.md) 的"明确不做"里列了 "AI 自动生成项目计划" 和 "第一版第三方集成"。本方案不违反这两条：

- Agent 是 Open API 的**另一个消费方**，不是自动生成项目计划的内置功能。
- Open API 和 MCP 适配层为**内部使用**，不做外部用户门户或公开第三方集成。

---

## 2. Agent 账户生命周期

Agent 账户是 `users.user_type = ai` 的普通用户行，其创建、授权、停用、删除完全复用现有用户管理机制，不新增独立流程。

### 2.1 创建

走现有**超级管理员创建用户**流程（`POST /api/v1/users`），只是 `user_type` 参数传 `ai`：

```text
POST /api/v1/users
{
  "account": "agent.weekly-report",
  "password": "...",               // 首次创建必须有密码
  "display_name": "周报生成 Agent",
  "system_role": "user",           // Agent 一律 user，不授予 super_admin
  "user_type": "ai",                 // ← 新增字段，标记为 AI
  "department_ids": [...]
}
```

创建后的正常流程：管理员为这个 Agent 账户**创建 API Key** → 把 API Key 交给运行 Agent 的一方 → Agent 启动 MCP Server 接入。

### 2.2 项目授权

Agent 账户和人类账户一样，被 `project_members` 记录授予项目角色：

```text
POST /api/v1/projects/{project_key}/members
{
  "user_id": "<agent_user_id>",
  "role": "member"    // manager / member / viewer
}
```

Agent 拿到 Member 角色后，就能在该项目下创建任务、流转任务、评论等。

### 2.3 API Key 的创建与吊销时机

| 时机 | 操作 |
|---|---|
| Agent 账户创建后 | 管理员或账户所有者调用 `POST /api/v1/me/api-keys`（或管理员路径）创建 API Key |
| Agent 需要轮换凭证 | 创建新 Key → Agent 切到新 Key → 吊销旧 Key |
| Agent 长期不用 | 吊销 API Key，不需要删除账户（保留审计记录） |
| Agent 被停用 | 先停用 `users.is_active = false`，再吊销所有 API Key |

### 2.4 停用与删除

完全复用现有机制：

- 停用：`PATCH /api/v1/users/{id}` 设置 `is_active = false`，API Key 验证会自动拒绝。
- 删除（逻辑）：调用现有用户删除流程，写 `deleted_at` / `deleted_by`。
- 删除或停用 Agent 账户后，其持有的 API Key 应同步吊销（避免账户恢复后 Key 仍有效）。

---

## 3. 三层架构

```text
┌─────────────────────────────────────────────────────────────┐
│  前端 SPA │ curl │ 脚本 │ CLI │ AI Agent                  │
└─────┬───────────┬───────┬────┬──────────────┬──────────────┘
      │           │       │    │               │
      │  Bearer JWT │ X-API-Key                │
      ▼           ▼       ▼    ▼               │
┌────────────────────────────────┐              │
│  Layer 1: Open API (REST)      │              │
│  /api/v1/projects             │              │
│  /api/v1/tasks                 │◄─────────────┘
│  /api/v1/comments              │  Agent 也可以
│  /api/v1/search                │  直接调 HTTP
│  ... 所有现有端点              │
│  + /api/v1/openapi.json       │  ← 机器可读 API 文档
└──────────┬─────────────────────┘
           │
           │  同一个 Key, 同一个 CurrentUser, 同一套 RBAC
           ▼
┌────────────────────────────────┐
│  Layer 2: API Key 认证层       │
│  扩展 CurrentUser 提取器       │
│  支持 Bearer JWT 或 X-API-Key  │
└────────────────────────────────┘

┌─────────────────────────────────────────────────────────────┐
│  Layer 3: MCP Adapter Server（独立进程，纯协议适配器）      │
│                                                             │
│  tools/list  → 返回 Agent 可用的工具列表                    │
│  tools/call  → 翻译成 HTTP 请求调用 Open API               │
│                                                             │
│  不做业务逻辑, 不存身份, 不判断权限, 只做协议转换 + 透传   │
└─────────────────────────────────────────────────────────────┘
```

| 层次 | 职责 | 不做什么 |
|---|---|---|
| **Open API** | 暴露所有业务能力；JWT + API Key 双路径认证；生成 OpenAPI 3.0 schema | 不感知 MCP；不感知 Agent 存在 |
| **API Key 认证层** | 给 Agent 提供安全的非密码认证方式；扩展 `CurrentUser` 提取器 | 不改变现有 RBAC 和 handler 逻辑 |
| **MCP Adapter** | 把 Open API 端点翻译成 MCP tool；让 Agent 能 "看懂" 和 "调用" | 不做业务逻辑；不保存用户身份；不做权限判断 |

为什么不把 MCP 直接做进 Open API？MCP 是特定协议，Open API 是通用协议。先有 Open API，脚本/CLI/第三方系统也能消费；MCP 是给 Agent 的便利层，随时可以换。

---

## 4. Layer 1: Open API 改造

### 4.1 users 表增加 user_type

```sql
ALTER TABLE users ADD COLUMN user_type TEXT NOT NULL DEFAULT 'human';
-- 取值: 'human' | 'ai'
```

Agent 账户就是普通 `users` 行，`system_role = user`，通过 `project_members` 被授予项目角色，**RBAC 完全复用**。所有外键（`reporter_id`、`assignee_id`、`reviewer_id`、`actor_user_id`）已经指向 `users.id`，Agent 自动能被引用。

### 4.2 新增 api_keys 表

Agent 不适合用密码登录流程，使用长时效 API Key（可吊销、可设置过期）。

### `api_keys`

| 字段 | 类型 | 约束 | 说明 |
|---|---|---|---|
| `id` | uuid | primary key | — |
| `user_id` | uuid | not null → users(id) | 绑定到哪个 users 行 |
| `name` | text | not null | 方便识别，如 "Jenkins CI Bot"、"研发部周报 Agent" |
| `key_prefix` | text | not null | 明文前 12 位，如 `proj_abc12345abcd...` |
| `key_hash` | text | not null unique | Argon2 哈希，数据库不存明文 |
| `last_used_at` | timestamptz | null | 上次被使用的时间 |
| `expires_at` | timestamptz | null | 可选过期时间 |
| `revoked_at` | timestamptz | null | 吊销时间 |
| `revoked_by` | uuid | null → users(id) | 谁吊销的 |
| `created_at` | timestamptz | not null | — |

Key 生成规则：`proj_` + 32 字节随机数 base64url 编码（约 50 字符）。创建时只在 API 响应里显示一次明文，数据库只存 hash。

吊销写 `revoked_at`，不物理删除，便于审计。

### 4.3 扩展 CurrentUser 提取器

现状：`CurrentUser` 只从 `Authorization: Bearer <JWT>` 解析。

改造：两条认证路径进同一个 `FromRequestParts` 实现，下游 handler 和 service 零改动：

```text
请求进来
  ├─ 有 Authorization: Bearer <token> ?
  │    └─ 尝试 decode 为 access JWT
  │         成功 → 构造 CurrentUser
  │         失败 → 继续往下
  ├─ 有 X-API-Key: <key> ?
  │    └─ 查 api_keys 表
  │         验证 key_hash、expires_at、revoked_at
  │         拿到 user_id → 查 users 确认 is_active = true
  │         构造同样结构的 CurrentUser
  └─ 都没有 → 返回 401 Unauthorized
```

扩展后的 `CurrentUser`：

```rust
pub struct CurrentUser {
    pub user_id: Uuid,
    pub account: String,
    pub system_role: SystemRole,
    pub user_type: UserType,  // human | ai
}
```

`user_type` 字段让下游 handler/service 在审计日志里能区分"人操作的还是 Agent 操作的"。

### 4.4 OpenAPI 3.0 Schema

使用 `utoipa` crate 给所有 handler 添加注解，自动生成：

```text
GET /api/v1/openapi.json   ← 机器可读的完整 API 描述
```

这是 MCP 层能"看懂"有哪些端点可用的前提，也是 Open API 作为资产的核心产出。

---

## 5. Layer 2: API Key 管理

### 5.1 API

```text
GET    /api/v1/me/api-keys         列出当前账户的 API Key（只返回 prefix，不返回明文）
POST   /api/v1/me/api-keys         创建 API Key，响应里返回一次明文
POST   /api/v1/me/api-keys/{id}/revoke    吊销 API Key
```

### 5.2 使用方式

```bash
# 人类用户（不变）
curl -H "Authorization: Bearer <jwt>" https://projecty/api/v1/tasks/PROJ-42

# Agent / 脚本 / CLI
curl -H "X-API-Key: proj_abc12345abcd..." https://projecty/api/v1/tasks/PROJ-42
```

### 5.3 约束

- 一个账户可以有多个 API Key（用于不同集成场景，便于分别吊销）。
- API Key 只能由所属账户或超级管理员吊销。
- API Key 过期或被吊销后立即失效，下次使用返回 401。
- 账户被停用（`is_active = false`）时，其所有 API Key 自动失效（验证时会检查 users.is_active）。
- 不在 `projecty` 内实现 API Key 速率限制逻辑，由基础设施（Nginx/网关/WAF）或应用中间件统一处理。

---

## 6. Layer 3: MCP Adapter Server

MCP Adapter 是独立进程（独立 crate：`projecty-mcp`），定位是**纯协议适配器**。它不做业务逻辑、不做权限判断、不保存用户身份——只把 MCP 协议翻译成 HTTP 请求透传给 Open API 层。

### 6.1 启动方式

Agent 启动 MCP Server 时传入 API Key：

```bash
# 环境变量（推荐）
PROJECTY_API_KEY=proj_abc12345abcd... \
PROJECTY_BASE_URL=https://projecty.example.com \
projecty-mcp-server

# 配置文件
projecty-mcp-server --config ~/.config/projecty/mcp.toml
```

配置示例：

```toml
base_url = "https://projecty.example.com"
api_key = "proj_abc12345abcd..."
```

MCP Server 启动时把 API Key 读进内存，**不额外落盘**。

### 6.2 协议翻译链路

```text
Agent 调用 MCP tool
  │
  ▼
MCP Server: tools/call { tool: "create_task", args: {...} }
  │
  ▼
翻译成 HTTP:
POST /api/v1/projects/{project_key}/tasks
Header: X-API-Key: proj_abc12345abcd...
Header: Accept: application/json
Body: { "title": "...", "priority": "high", ... }
  │
  ▼
Open API 层: 鉴权 → 权限判断 → 业务逻辑 → 审计 → 返回 JSON
  │
  ▼
MCP Server 把 JSON 包装成 MCP tool result 返回给 Agent
```

身份透传全程自动：MCP Server 把 API Key 作为 `X-API-Key` header 发出，Open API 层解析后得到同一个 `CurrentUser`。审计日志里 `actor_user_id` 就是这个 Agent 账户的 `users.id`。

### 6.3 MCP Tool 映射

MCP tool 不是 REST 端点的 1:1 映射，而是按 Agent 的使用场景重新组织。**工具全集以
`mcp-adapter/src/tools.rs` 为准**（数量随版本演进，不在文档里写死；下表只是 v1 时期的
代表性示例，部分工具名已改名或合并）：

| MCP Tool | 调用的 Open API | 说明 |
|---|---|---|
| `list_projects` | `GET /api/v1/projects` | 列出我能看到的所有项目 |
| `search_tasks` | `GET /api/v1/search?keyword=` | 全局关键字搜索 |
| `create_task` | `POST /api/v1/projects/{key}/tasks` | 创建主任务 |
| `transition_task` | `POST /api/v1/tasks/{key}/transition` | 流转到指定状态 |
| `update_task` | `PATCH /api/v1/tasks/{key}` | 修改标题/负责人/优先级/截止日期等 |
| `comment_task` | `POST /api/v1/tasks/{key}/comments` | 发表评论 |
| `wiki_read_content` / `wiki_write_content` | Wiki 正文读写 | 写前必读，`base_version` 乐观锁 |
| `wiki_list_annotations` / `wiki_resolve_annotation` | 文档行批注 | 查看批注 / 处理完后标记解决 |

每个 MCP tool 的 `description` 必须包含业务约束说明。例如 `transition_task` 的 description：

> "将任务流转到指定状态。注意：只有任务的 reviewer（评审人）或超级管理员才能把任务流转到'已完成'状态；子任务不能再创建子任务。"

Agent 读了 description 就知道什么时候能调、有什么约束。

### 6.4 返回值规范

MCP tool 的返回值**只包含业务数据**，不包含任何认证相关字段、内部字段或错误堆栈。

好的返回：

```json
{
  "content": [
    {
      "type": "text",
      "text": "{\"task_key\":\"PROJ-42\",\"title\":\"实现 Open API\",\"status\":\"进行中\",\"assigned_to\":null}"
    }
  ]
}
```

绝对不能返回：

```json
{
  "_internal": {
    "api_key_hash": "...",
    "jwt": "...",
    "sql_query": "..."
  }
}
```

### 6.5 MCP Server 实现约束

- **无状态**：每次请求独立，不缓存会话。API Key 启动时加载一次到内存。
- **传输**：stdio（默认）与 Streamable HTTP（`--http` / `--http-port`，默认 7860，两者互斥），均为 MCP 协议 2025-03-26 的 JSON-RPC 实现（以 `mcp-adapter/src/main.rs` 实际参数为准）。
- **错误透传**：Open API 返回的错误（400/401/403/404/409/500）翻译为 MCP 的 error response，错误信息要清晰但不泄露内部实现。
- **不做重试**：网络异常或 5xx 错误直接返回给 Agent，由 Agent 决定是否重试。
- **不做限流**：限流由 Open API 层的中间件或基础设施处理。

---

## 7. 安全设计

### 7.1 密钥管理

- API Key 明文**只在创建时显示一次**，之后数据库只存 SHA-256 hash（32 字节随机串本身已是高熵，不需要 Argon2 的内存硬抗爆破；人类密码仍用 Argon2）。校验走常量时间比较，避免时序侧信道。
- MCP Server 的 API Key 从环境变量或配置文件读取，**不写入仓库**。
- `.env.example` 和 `mcp.example.toml` 只放占位值，不放真实密钥。
- 任何 tool 的返回值中不包含 token/secret 的任何片段（包括掩码）。

### 7.2 速率限制

在 Open API 层的 HTTP 中间件实现 per-user rate limiting：

| 请求类型 | 默认配额 |
|---|---|
| 读请求（GET） | 300 次/分钟 |
| 写请求（POST/PATCH/DELETE） | 60 次/分钟 |

配额可配置。不同 `user_type`（human / ai）可以有不同配额。超限返回 `429 Too Many Requests` + `Retry-After` header。

### 7.3 审计

所有操作仍然走现有的 `operation_logs` 表，`actor_user_id` 记录 Agent 账号的 `users.id`，审计自然归因。

建议在 `operation_logs` 表增加 `actor_user_type` 字段，便于快速过滤：

```sql
ALTER TABLE operation_logs ADD COLUMN actor_user_type TEXT NOT NULL DEFAULT 'human';
```

### 7.4 高危操作审批（✅ 已实现，L2 高危变更审批）

> 本节原写"v1 不实现，预留"，已过期。**当前状态（2026-10-24 核对代码）**：

- 每把 API Key 一个开关 `api_keys.require_approval_for_high_risk`（前端 设置 → API Key → 「高危审批」列，仅本人/超管可改）；
- 开启后，该 Key 的 update 若命中**负责人 / 评审人 / 截止时间 / 预估工时**四类字段，变更**不落库**，改为挂一张 `pending_changes` 审批单，响应体带 `pending_change` 摘要（`tasks/service.rs:975` 起）；
- 审批人在 Web 端「通知与审批」页（`PendingChangesPanel`）批准 → 变更自动应用并写 operation_log；拒绝 → 单据保留理由、变更丢弃。**批准/拒绝只在 Web 会话可用**，Agent 侧只能查询（`get_pending_change`）；
- web 会话不经过这道闸（`api_key_require_approval` 恒 false），非高危字段也不经过；
- 与状态流转规则表里的 `require_approval` 动作无关 —— 那个是历史占位、等价 block（docs/16 §6）。

---

## 8. 实现路径

```text
Phase 1 — Open API 基础设施（后端改造）
├── Migration: users.user_type
├── Migration: api_keys 表
├── Migration: operation_logs.actor_user_type（可选）
├── Service: 创建/验证/吊销 API Key
├── 扩展 CurrentUser 提取器：支持 X-API-Key 路径
├── API Key 管理路由：/me/api-keys, /users/{id}/api-keys
├── utoipa 注解 → 自动生成 /openapi.json
└── 现有所有业务 handler / service 零改动 ✅

Phase 2 — API Key 管理界面（前端）
├── 用户管理支持 user_type 筛选
├── 个人设置页面：创建/吊销自己的 API Key
├── 用户详情页（管理员）：管理任意账户的 API Key
└── 审计日志支持按 actor_user_type 过滤

Phase 3 — MCP Adapter Server（独立 crate: projecty-mcp）
├── Cargo.toml 初始化
├── MCP 协议最小实现（stdio JSON-RPC）
├── Open API HTTP 客户端（reqwest）
├── 逐个实现 tool → Open API 映射（见 6.3 节）
└── README: 启动方式、配置方法、Agent 集成示例

Phase 4 — 安全加固
├── per-user rate limit 中间件
├── 审计日志完整接入 actor_user_type
└── 高危操作 Agent 审批机制（✅ 已上线，见 §7.4）
```

---

## 9. 测试用例

Phase 1 必须至少覆盖：

1. 正常 JWT 登录的 `CurrentUser` 提取不受影响。
2. 有效的 `X-API-Key` 头能正确解析并构造 `CurrentUser`。
3. 无效/过期/已吊销的 API Key 返回 401。
4. 停用账户的 API Key 返回 401。
5. 同一个 API Key 调用 `/tasks`、`/projects`、`/comments` 等不同业务端点，`CurrentUser` 身份保持一致。
6. API Key 创建时返回明文，但之后查询接口只返回 `key_prefix`，不返回明文。
7. 吊销 API Key 后立即失效。
8. Agent 账户创建的任务，`reporter_id` 指向该 Agent 的 `users.id`。
9. Agent 账户的操作被写入 `operation_logs`，`actor_user_id` 正确，`actor_user_type = ai`。
10. 尝试用 API Key 访问不存在/已删除的资源，返回与 JWT 路径一致的错误。

---

## 10. 明确不做

- 不把 MCP 协议直接嵌入 Open API 进程（做成独立 crate）。
- 不实现固定身份代理（MCP Server 不共享 API Key）。
- 不在 MCP Server 里做业务逻辑或权限判断。
- 不为 Agent 定义独立的角色或权限体系——完全复用现有 RBAC。
- v1 不做 SSE/Webhook 推送，Agent 用现有查询接口轮询。
- v1 不做 Agent 操作的人机审批。（**已过期**：L2 高危变更审批已上线，见 §7.4 —— 无人值守 Key 改四类高危字段挂审批单，Web 端批准才生效。）
