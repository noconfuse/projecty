# 12 — Agent 审计与状态流转规则设计

> **文档状态**：Session Summary（已实现功能的回溯总结）
> **创建日期**：2026-10-01
> **上级文档**：[00-项目管理服务设计文档索引](./00-项目管理服务设计文档.md)
> **相关文档**：[04-操作日志与导出设计](./04-操作日志与导出设计.md)、[10-AI-Agent与OpenAPI设计](./10-AI-Agent与OpenAPI设计.md)

---

## 1. 背景

Projecty 在引入 MCP Adapter 让 AI agent 调用 API 之后，出现两个迫切问题：

1. **Agent 操作不可见** — agent 通过 API Key 调用 REST API，和 human 用户走同一套 handler，但无法区分"这条操作是谁（哪个 agent、什么模型、什么意图）做的"。管理员不知道 agent 改了哪些任务、用什么参数改的、有没有风险。
2. **状态流转硬编码** — `ensure_transition_allowed()` 把权限逻辑写死在 Rust 代码里：manager 任意流转、reviewer 任意流转、assignee 不能标记 done、其他全拒绝。每个项目一样，无法定制。合规团队想加 "done 回退需要审批" 改不了，敏捷团队想让 assignee 也能 done 也改不了。

本次 session 一次性解决这两个问题。

---

## 2. Agent 审计中间件

### 2.1 架构

```
请求链路:

  MCP Adapter / OpenAPI
    │  X-Request-Source: mcp
    │  X-MCP-Agent-Info: {name, version, model}
    │  X-API-Key: sk_xxx
    ▼
  ┌─ agent_audit_capture (middleware, 零DB) ─┐
  │  读 request body JSON → input_snapshot    │
  │  读 X-MCP-Agent-Info → agent_info         │
  │  塞入 request.extensions                  │
  │  human 请求直接 next.run()，零开销         │
  └──────────────┬───────────────────────────┘
                 ▼
  ┌─ CurrentUser extractor ─┐
  │  读 extensions → audit_ctx│
  │  API Key 认证 → api_key_id │
  └──────────────┬───────────┘
                 ▼
  ┌─ handler ───────────────────────────────┐
  │  write_xxx_log(&current_user, ...)       │
  │  ┌─ operation_logs::ActiveModel ──┐      │
  │  │ actor_user_id: user_id          │      │
  │  │ module: "task" (硬编码)         │      │
  │  │ request_source: "mcp"           │      │
  │  │ api_key_id: Some(key_id)        │      │
  │  │ input_snapshot: JSON body       │      │
  │  │ agent_info: {name, model}       │      │
  │  └─────────────────────────────────┘      │
  │  .insert(txn)  ← 一次写完, 同事务         │
  └──────────────────────────────────────────┘
```

### 2.2 核心设计决策

| 决策 | 理由 |
|------|------|
| middleware **零 DB 操作** | 只做 HTTP 层信息采集 + extensions 注入，handler 一次 INSERT 和业务事务同生共死 |
| module **handler 硬编码** | middleware 不推断 module、不碰 path，避免 handler-module 和 path-module 不一致 |
| request_source **区分来源** | web（human 浏览器）/ mcp（AI agent）/ openapi（第三方集成）/ system（内部） |
| 一次 MCP 请求 → DB **一条 row** | request_source / api_key_id / input_snapshot / output_snapshot / agent_info 全在同一条 operation_logs |
| output_snapshot **暂为 None** | 需要在 wrapper handler 里序列化响应 struct，后续补充 |

### 2.3 operation_logs 表扩展

```sql
-- m20261001_000042_operation_logs_review.rs + m20260930 系列
ALTER TABLE operation_logs ADD COLUMN request_source TEXT DEFAULT 'web';
ALTER TABLE operation_logs ADD COLUMN api_key_id UUID NULL;
ALTER TABLE operation_logs ADD COLUMN input_snapshot JSONB;
ALTER TABLE operation_logs ADD COLUMN output_snapshot JSONB;
ALTER TABLE operation_logs ADD COLUMN agent_info JSONB;
```

---

## 3. 审计仪表盘

### 3.1 角色分层三视角

| 视角 | 谁能看 | 数据范围 | 默认筛选 |
|------|--------|----------|----------|
| **全局管理员** | super_admin | 全量 operation_logs | 无 |
| **PM** | project_members.role=manager | 自己是 manager 的项目内的日志 | project_id + request_source=mcp |
| **普通成员** | 所有登录用户 | 自己的操作 + 自己被 AI 改动的任务 | actor_user_id=自己 |

前端自动切换：登录用户如果是 super_admin 显示全局仪表盘，如果是某个项目的 manager 显示该项目视角，否则只看自己。

### 3.2 Humanize 后端增强

OperationLogView 新增 8 个 humanize 字段：

```rust
pub actor_name: String;
pub project_name: Option<String>;
pub task_key: Option<String>;
pub task_title: Option<String>;
pub from_status_name: Option<String>;
pub to_status_name: Option<String>;
pub assignee_name: Option<String>;
pub human_summary: String;  // "🤖 codex 把 ALT6-12 从「进行中」改为「评审中」"
```

后端通过 `enrich_logs(db, rows)` 函数 **内存批量 gather**：遍历 rows 收集所有 UUID（project_id / task_id / actor_user_id + diff 内的 from_status_id/to_status_id + snapshot 内的 assignee_id），4 次批量查询（projects / tasks / users / project_statuses），逐行拼装 human_summary 和各字段。

### 3.3 风险检测

前端实时计算（纯前端，不依赖后端），5 条规则叠加升级：

| 规则 | 触发条件 | 等级 |
|------|----------|------|
| 已完成被回退 | diff from_status.category='done' | high |
| 状态短时间震荡 | 同 task 30 分钟内 ≥3 次 transition | high |
| 批量异常 | 同 api_key 1 分钟内改 >10 个不同 task | medium |
| Agent/Human 操作冲突 | agent 和 human 5 分钟内对同一 task 做互斥操作 | medium |
| 叠加升级 | 命中 ≥3 条 | critical |

### 3.4 人工纠偏

**核心原则：审计记录不可变，纠偏通过打标签 + 正常业务操作实现**

```sql
ALTER TABLE operation_logs ADD COLUMN review_status TEXT DEFAULT 'none'
  CHECK (review_status IN ('none','flagged','acknowledged','corrected','disputed'));
ALTER TABLE operation_logs ADD COLUMN review_note TEXT NULL;
ALTER TABLE operation_logs ADD COLUMN reviewed_by UUID NULL REFERENCES users(id);
ALTER TABLE operation_logs ADD COLUMN reviewed_at TIMESTAMPTZ NULL;
```

| 操作 | 接口 | 逻辑 |
|------|------|------|
| 标记风险/确认 | `POST /operation-logs/{id}/review` | 更新 review_status + review_note + reviewed_by + reviewed_at |
| 撤回 agent 操作 | `POST /operation-logs/{id}/revert` | 前置: 这条 log 是 agent 产生的 + task 最新 log 就是当前 log（没人在 agent 之后改过）→ 从 snapshot 取操作前状态 → 走正常 transition()（产生新的 web operation_log）→ 标记原 log review_status='corrected' |

**关键约束**：revert 必须检查"无后续 human 操作"，否则可能覆盖别人的正确工作。

### 3.5 Agent 轨迹可视化

按 **api_key_id + agent_name + agent_model** 组合分组（不是只按 agent_info.name 去重），展示每个 agent 身份的完整调用轨迹：时间线 + input_snapshot 意图预览 + 成功/失败状态。

---

## 4. 状态流转规则引擎

### 4.1 从硬编码到规则表

**删除了** `ensure_transition_allowed()` 函数（5 行 if-else，每个项目一样）。

**替换为** `project_transition_rules` 表驱动。

```sql
CREATE TABLE project_transition_rules (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    from_category   TEXT,          -- NULL = 通配
    to_category     TEXT,          -- NULL = 通配
    project_role    TEXT,          -- NULL = 通配 ('manager'|'member'|'viewer')
    task_relation   TEXT,          -- NULL = 通配 ('assignee'|'reviewer'|'reporter')
    action          TEXT NOT NULL CHECK (action IN ('allow','block','require_approval')),
    priority        INT NOT NULL DEFAULT 0,  -- 数字越大越优先
    created_at      TIMESTAMPTZ DEFAULT NOW(),
    UNIQUE(project_id, from_category, to_category, project_role, task_relation)
);
```

### 4.2 匹配算法

```
resolve_transition_rule(project_id, from_category, to_category, project_role, task_relation):

  1. 查 rules WHERE project_id = ?
     AND (from_category IS NULL OR from_category = from_cat)
     AND (to_category IS NULL OR to_category = to_cat)
     AND (project_role IS NULL OR project_role = role)
     AND (task_relation IS NULL OR task_relation = relation)

  2. ORDER BY priority DESC LIMIT 1

  3. 每次 transition 必须命中一条规则（兜底 priority=0 block 保证安全）
```

### 4.3 默认规则集（完全等价于旧硬编码）

| priority | from | to | role | relation | action | 覆盖 |
|----------|------|----|------|----------|--------|------|
| **100** | * | * | manager | * | allow | manager 一切放行 |
| **95** | * | * | * | reviewer | allow | reviewer 一切放行 |
| **90** | done | * | * | * | require_approval | ~~done 回退需要审批~~ —— 该位从未接流程，现按 block 处理，且这条规则已不再生成（见 §6） |
| **85** | * | done | * | assignee | block | assignee 不能自己 done |
| **80** | * | * | * | assignee | allow | assignee 非 done 放行 |
| **75~** | * | {cat} | member | * | allow | member 能到哪些 category |
| **0** | * | * | * | * | block | 兜底，保证安全 |

### 4.4 规则变更也进 operation_logs

create / update / delete / apply_matrix 四个函数都写 operation_logs，module='transition_rules'，保证审计完整。

---

## 5. 矩阵编辑器（PM 可视化配置）

### 5.1 双模式

```
🎯 简单模式（默认，90% 场景）
  角色 × 状态 category 矩阵表
  勾勾选选 → 后端原子替换规则集
  
⚙️ 高级模式（需要精细控制时）
  规则表 CRUD + priority ±5 + 兜底保护
```

### 5.2 矩阵 → 规则 原子替换

```
apply_matrix_policy(project_id, MatrixPolicyRequest):
  txn.begin()
  DELETE FROM project_transition_rules WHERE project_id = ?
  INSERT 新规则（按 priority 递减生成）
  txn.commit()
```

事务保证项目规则和矩阵配置同生共死。

### 5.3 反向推导

```
get_matrix_policy(project_id):
  扫描所有 allow 规则
  → 从 project_role + to_category 聚合出 role_to_categories
  → 从 task_relation + to_category 聚合出 relation_to_categories
  → 返回 MatrixPolicyRequest 给前端回填
```

### 5.4 额外开关

| 开关 | 说明 | 状态 |
|------|------|------|
| ~~Agent 不能改状态~~ | 规则表没有 actor_type 列 | ❌ 已删除（agent 继承账号权限，不单独区分） |
| ~~done 回退需 PM 审批~~ | 曾计划生成 from=done 的 require_approval 规则 | ❌ 已从 UI 与 `MatrixPolicyRequest` 移除（2026-10-24 核对：请求体里只有 `require_handover_on_review` / `handover_task_types` / `allow_incomplete_subtasks`，没有审批位）。矩阵里真正在用的额外开关是**评审交接单**和**子任务未完成可进评审** |
| 进/出「评审中」需交接单 | `require_handover_on_review`，一开关统管进出两条 require_handover 规则 | ✅ 在用 |
| 允许子任务未完成进「评审中」 | `allow_incomplete_subtasks` | ✅ 在用 |

---

## 6. require_approval 的决策：暂停

> **⚠️ 别把两个"审批"混成一个（2026-10-24 核对代码）**：本节说的 `require_approval` 是**状态流转规则表里的一个 action 取值**，它是历史占位、从未接上流程，命中即等价于拒绝。**已上线的审批是另一套东西** —— L2 高危变更审批（`pending_changes` 表 + 每把 API Key 上的 `require_approval_for_high_risk` 开关，设置 → API Key 逐行的「高危审批」）：开启后 Agent 改任务负责人/评审人/截止时间/预估工时不落库，挂成审批单，在「通知与审批」页由人批准后生效。两者的触发面完全不同（流转规则管"状态能不能推"，L2 管"关键字段能不能改"）。

### 6.1 为什么暂停

action='require_approval' 在规则表里能存在，但 handler 层目前只返回 `Err("此操作需要审批")`，没有后续流程。

要实现完整审批流需要：

1. `approval_requests` 表（申请人、审批人、状态、关联 log、payload）
2. 审批流程 API（创建审批请求、审批通过、审批拒绝、自动执行 transition）
3. 通知系统（通知 PM 有待审批）
4. 超时处理
5. 审批历史

**过重**。实际场景中，"审批"就是"PM 手动操作一下"——PM 本来就有 manager 权限（priority=100 allow 一切），可以直接做任何 transition。所以 require_approval 暂时等价于 block + "联系 PM 手动调整"。

### 6.2 未来扩展路径

如果以后真的需要复杂审批（多级别审批、超时升级、SLA），再建 approval_requests 表。规则表 action='require_approval' 不需要改，只需要在 handler 层把 return Err 替换成创建 approval_request 的逻辑即可。

---

## 7. Agent 权限的最终决策

**Agent 和 human 不做权限区分。**

- agent 用 API Key 认证，API Key 绑定一个 user 账号
- agent 的所有权限 = 该 user 账号的权限（project_role + task_relation + RBAC）
- request_source 只用于**审计追踪**（这条操作来自 mcp/openapi/web），不用于**权限控制**
- 如果 PM 想让 agent 权限受限，给 API Key 绑定一个低权限账号（比如 member + 不分配 assignee）即可

---

## 8. 改动文件清单

### 后端

| 文件 | 说明 |
|------|------|
| `entity/src/operation_logs.rs` | +5 审计字段 +4 review 字段 |
| `entity/src/project_transition_rules.rs` | 新建 |
| `migrations/src/m20260930_*` | 多个审计字段迁移 |
| `migrations/src/m20261001_000042_operation_logs_review.rs` | review 字段 |
| `migrations/src/m20261001_000043_project_transition_rules.rs` | 规则表 + 回填默认规则 |
| `src/http/extractors.rs` | AgentAuditContext + CurrentUser 扩展 |
| `src/http/middleware.rs` | agent_audit_capture（瘦身为 extensions 注入） |
| `src/modules/transition_rules/mod.rs` | 新建 |
| `src/modules/transition_rules/service.rs` | resolve_transition_rule + apply_matrix_policy + get_matrix_policy + CRUD + 审计 |
| `src/modules/transition_rules/handlers.rs` | 完整 CRUD + matrix GET/PUT |
| `src/modules/transition_rules/routes.rs` | 完整路由 |
| `src/modules/tasks/service.rs` | 删 ensure_transition_allowed，统一走规则表 |
| `src/modules/projects/service.rs` | 新项目自动生成默认规则 |
| `src/modules/audit/service.rs` | admin_logs + admin_logs_stats + humanize enrich_logs |

### 前端

| 文件 | 说明 |
|------|------|
| `api/types.ts` | OperationLog +8 humanize 字段 + ReviewStatus + MatrixPolicy |
| `api/audit.ts` | LogFilters + listAdminLogs + reviewLog + revertLog |
| `api/transition-rules.ts` | CRUD + matrix GET/PUT |
| `components/audit/RiskBadge.svelte` | 风险等级 badge |
| `components/audit/AuditDetailModal.svelte` | 审计详情弹层（结构化卡片 + JSON 折叠 + 人工纠偏） |
| `components/audit/AgentTraces.svelte` | Agent 轨迹时间线 |
| `components/audit/risk.ts` | computeRisk() 5 条规则 |
| `components/rules/TransitionRuleEditor.svelte` | 双模式：矩阵表 + 规则表 |
| `settings/audit-logs/+page.svelte` | 全局审计仪表盘（三视角自动切换 + 统计卡） |
| `projects/[projectKey]/logs/+page.svelte` | 项目级审计日志 |
| `projects/[projectKey]/settings/+page.svelte` | 嵌入 TransitionRuleEditor |

---

## 9. 流程纠正

本次 session 存在"先写代码后补设计"的问题，已纠正为：

```
正确流程（后续严格执行）:
  需求 → 设计文档（docs/）→ 评审对齐 → 写代码 → 验证 → 总结
```

文档先行，评审通过后再动手写代码。

---

## 10. 可继续做的

| 项目 | 优先级 | 说明 |
|------|--------|------|
| 风险检测后端聚合 | 中 | 当前前端 risk.ts 自己算，量大时有性能问题。可以后端 `/stats` 里加风险标记聚合，基于规则表判断"谁违反了项目规则" |
| output_snapshot | 低 | handler 里还是 None，需要在 wrapper 里序列化响应 body |
| 清理旧 agent_audit 历史数据 | 低 | DB 里之前 middleware 写的 `module=agent_audit` 旧记录可以清掉 |
| 规则表 action 字段后端校验 | 低 | 现在前端保证 allow/block/require_approval，后端没强制 CHECK 约束 |
| create_task action 字段统一校验 | 低 | 确保所有规则表 action 值后端强制校验 |
| require_approval 审批流 | 极低 | 暂停，理由见第 6 节。未来需要时再加 approval_requests 表 |
