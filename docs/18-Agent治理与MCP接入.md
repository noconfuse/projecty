# 18 — Agent 治理与 MCP 接入

> **文档状态**：已实现
> **撰写日期**：2026-10-05
> **关联文档**：[10-AI Agent 与 OpenAPI 设计](./10-AI-Agent与OpenAPI设计.md)、[12-Agent 审计与状态规则设计](./12-Agent审计与状态规则设计.md)、[13-操作审计与日志系统设计](./13-操作审计与日志系统设计.md)、[14-风险检测与异常告警设计](./14-风险检测与异常告警设计.md)、[17-Agent 接入与引导层设计](./17-Agent接入与引导层设计.md)

本文只记录 Agent 治理的**已落地技术机制**：熔断、MCP 传输、审计异常扫描，以及身份串接的取舍。本地运行器 `agentd` 的设计文档未开源。

---

## 1. 机制总览

Agent 通过 MCP Adapter（`projecty-mcp`）调用后端 Open API。后端不内置 Agent 平台，只负责三件事：

| 能力 | 实现位置 | 说明 |
| --- | --- | --- |
| 身份与权限 | `http/extractors.rs`、`application/authz.rs` | `X-API-Key` 解析为用户身份，写操作继续走 RBAC |
| 熔断 | `http/middleware.rs` 的 `kill_switch_check` | 激活后阻断全部写请求，读请求放行 |
| 审计与异常 | `modules/audit/` | 全量操作日志、静态风险、时序异常扫描 |

---

## 2. 全局 Kill Switch

### 行为

- 激活后，`POST / PATCH / PUT / DELETE` 一律返回 `503 kill_switch_active`，GET / HEAD 不受影响
- 恢复通道始终放行：`/api/v1/admin/kill-switch` 本身、`/auth/login`、`/auth/refresh`、`/auth/logout`、`/auth/agent-ticket`、`/auth/agent-exchange`
- 状态缓存在 `AppState.kill_switch`（`Arc<RwLock<bool>>`），每个写请求只读内存，不查库
- 启动时从 `system_settings` 读一次；Admin API 切换时同步更新缓存并落库

### 入口

- Admin API：`GET /api/v1/admin/kill-switch`、`POST /api/v1/admin/kill-switch`（仅超管）
- 前端：`设置 → 系统管理 → 安全控制台`
- 存储：`system_settings` 的 `kill_switch_active` / `reason` / `by` / `at`

### 与吊销 API Key 的分工

吊销需要先定位具体 Key；Kill Switch 跳过定位，先全停，再排查。它处理的是「不确定哪个 Agent 在失控」的场景。

---

## 3. MCP Adapter 传输

`mcp-adapter/` 是独立进程，把 MCP tool 调用翻译为后端 HTTP 请求。

### stdio（默认）

- 单进程单会话，从 stdin 读 JSON-RPC，向 stdout 写响应
- 适用于 Cursor / Claude Desktop 等本地拉起适配器的客户端

### Streamable HTTP

启动：

```bash
projecty-mcp --http --http-port 7860
```

- 单端点 `POST /mcp`，请求与响应均为 `application/json`
- 支持 JSON-RPC batch；纯 notification 请求返回 `202 Accepted` 无 body
- `GET /mcp` 不支持 SSE，返回 405
- `DELETE /mcp` 由客户端主动结束会话
- `initialize` 时分配 `Mcp-Session-Id`，后续请求必须携带

会话管理：

- 内存 `HashMap<String, McpSession>`，每个 session 一份 `McpApp` 与独立 `AgentInfo`，多 Agent 并发不会互相覆盖审计身份
- 底层 `reqwest::Client` 共享连接池
- 空闲 30 分钟由后台 sweep 清理；客户端断开不一定发 DELETE，靠 sweep 兜底

> HTTP 模式默认监听 `0.0.0.0:7860`。部署时应放在可信网络内，或由反向代理统一做 TLS 与访问控制。

---

## 4. 审计异常扫描

规则总表见 [14-风险检测与异常告警设计](./14-风险检测与异常告警设计.md)。与 Agent 治理直接相关的四类：

| 编号 | 触发条件 | 风险 |
| --- | --- | --- |
| A8 | 单 API Key 10 分钟内被流转规则拒绝 ≥3 次（只看 mcp / openapi） | 慢速拒绝风暴 |
| A13 | 单 API Key 1 分钟内 `blocked` ≥5 次 | 急性拒绝突发，疑似死循环或参数错乱 |
| A14 | 同一任务 10 分钟内被 Agent 流转 ≥10 次 | 状态 churn，编排混乱或反复重试 |
| A15 | Kill Switch 激活后 10 秒宽限外仍有成功写日志 | 旁路信号，正常应为 0 |

关联与跳转：

- `alert_events.sample_log_ids` 保存命中的操作日志，A 系列存聚合样本，H 系列冗余单条
- 前端审计页「异常事件 → 查看关联日志」按 `task_id` + 操作者 + 时间窗跳转到日志页并自动筛选

实现：`backend/src/modules/audit/anomalies.rs`、`backend/src/modules/audit/alert_scanner.rs`。

---

## 5. 身份串接

`operation_logs` 记录 `api_key_id`、`request_source` 与 `agent_info`（name / version / model）。前端 AgentTraces 用 `api_key_id::agent_name::agent_model` 三元组聚合，再按日期分天展示。

暂不引入 `mcp_session_id`：

- 现有三元组 + 日期分组已能回答「这个 Agent 上午做了什么」
- 单次本地 Agent 会话的调用量有限，时间线足够
- 引入 session 需要改 migration、entity、中间件、MCP Adapter、全部审计写入点和前端，联动成本高
- 等出现多 Agent 编排、自动重试等真正需要单进程粒度的场景再加

---

## 6. 暂不做的 Key 级权限粒度

最初规划过 `allowed_tools` 与 `risk_level`，暂不实现：

- 当前权限模型是 RBAC（Member / Manager / Viewer），再叠一层 Key 白名单会让实际权限变成两层交集，组合复杂
- `allowed_tools` 与 `risk_level` 语义重叠，保留一个即可
- Key 泄漏的首选处置是吊销 + Kill Switch，不是细粒度白名单
- 更合适的方向是 PBAC，但属于架构级改造，应独立规划

---

## 7. 术语

| 术语 | 定义 |
| --- | --- |
| MCP | Model Context Protocol，Agent 工具集成标准 |
| MCP Adapter | `projecty-mcp` 独立进程，把 MCP tool 调用翻译为后端 HTTP 请求 |
| Kill Switch | 全局紧急开关，激活后所有写操作返回 503 |
| BYOA | Bring Your Own Agent，用户自带 Agent 客户端接入 |
