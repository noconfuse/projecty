# 17 — Agent 接入与引导层设计

> **文档状态**：已落地（as-built 技术方案；v3 渐进式披露为后续设计）
> **改写日期**：2026-10-05（按当前代码实际全量重写；行号引用以当日代码为准，会随演进漂移，以符号名为准）
> **关联文档**：[10-AI-Agent与OpenAPI设计](./10-AI-Agent与OpenAPI设计.md)（三层架构）、[14-风险检测与异常告警设计](./14-风险检测与异常告警设计.md)（A8 与告警闭环）、[16-状态流转规则引擎设计](./16-状态流转规则引擎设计.md)（规则拦截文案）、[13-操作审计与日志系统设计](./13-操作审计与日志系统设计.md)

---

## 1. 定位：三层体系中的引导层

"让 agent 按期望运行"是三层体系问题：

| 层 | 内容 | 实现 |
|----|------|------|
| **引导层** | 角色 Skill、操作规范、提示词、错误消息 | 本文档 |
| **工具层** | MCP tools（mcp-adapter） | §3 |
| **兜底层** | RBAC + 规则引擎 + A8 告警 + 审计 | docs/16、docs/14、docs/13 |

**核心定位**：引导层是**成功率放大器，不是安全措施**。提示词是软引导，agent 可以不听话；防越权防破坏永远靠兜底层的硬约束。引导层的目标是"让 agent 一次做对、少撞规则"——这个定位决定了 skill 该写什么（操作规范）、不写什么（安全条款）。

---

## 2. 认证与身份模型

### 2.1 API Key = 用户身份的完整克隆

extractors 先试 Bearer 再试 X-API-Key，两种凭证产出等价 `CurrentUser`。这是设计前提，也是治理对象。

### 2.2 身份治理"不放，而非堵"（SessionUser）

身份治理端点（改密、API Key 管理、用户管理、邀请）只接受交互式会话，API Key 请求天然到不了——**不是**中间件黑名单（默认放行、枚举禁止，新端点忘加就漏），而是端点在 handler 参数中声明认证要求：

- 实现：`SessionUser` 提取器（`backend/src/http/extractors.rs:204-231`，:204-205 注释写明"不放，而非堵"原则）；
- 使用点（11 个端点）：`auth/handlers.rs`（改密 + api-keys 管理）、`users/handlers.rs`、`invites/handlers.rs`。

### 2.3 request_source 由认证方式派生（不可伪造）

`RequestSource::from_api_key_header`（extractors.rs:48-55，调用点 :167）：API Key 请求只认 `mcp`、其余归 `openapi`；Bearer → `web`（:126）。header 自报的 `web`/`system` 无效——伪造来源规避检测、跳过 agent 上下文注入、使 revert 拒绝纠偏的路径全部封死。这是 docs/14 全部按来源聚合/分类的检测前提。

---

## 3. 工具层：MCP 工具

### 3.1 工具注册

实现：`mcp-adapter/src/tools.rs` 的 `all_tools()`（:8-101），工具定义经 `td()` 帮助函数（:105-121）构造。`tools/list` 无条件全量返回（main.rs 对 tools/list 无过滤），覆盖 tasks / projects / wiki / comments / milestones / periods / departments / users / work_logs / notifications / wiki_links / export 等模块。

### 3.2 description 规范

description 是 agent 选工具时**唯一必看**的"文档"。全部工具采用「事实+边界」风格：

```
用途一句。何时用 / 何时改用别的工具。关键参数禁忌或前置查询。常见错误与关联工具。
```

示例（create_task 改写后）：

> 在项目下创建主任务。单个创建用本工具；一次要建两张以上、或要跟人定分工和依赖，先调 propose_decomposition 出整体计划让人确认。任务要进「评审中」必须有评审人：指派给别人又没填 reviewer_id 时，系统把创建者设为评审人。创建后处于项目初始状态，后续流转用 transition_task。

注意这里用的是**形态条件**（「一次要建两张以上」），不是措辞词表（「用户说拆需求/排期/规划任务时…」）。词表是过拟合：长尾表达永远列不完，同一件事还会被重复说两遍，把描述撑到四百多字。形态条件可判定，任何措辞都能命中 —— 2026-11-23 在 `propose_decomposition` 上踩过这一脚。

流程性指令保留在技能包（§5），避免过拟合与上下文膨胀。

**eval 驱动修复实录**：create_task 的 task_type 改 8 值 enum_schema（消灭 story/task/review 幻觉）、import_tasks CSV 注明合法取值、dry_run 宽松解析（布尔/"True" 兼容）。三轮对照后 import_tasks 发现率 0→3/3 场景首调、task_type 幻觉消失。

---

## 4. 错误消息即提示词

### 4.1 链路（零架构改动）

后端 4xx/409 → `client.rs` 构造错误文本 → main.rs `isError=true` → **agent 原文读到**。地基本就在，要做的是把后端错误文案从"陈述事实"升级为"结论 + 建议动作"。

### 4.2 文案规范

错误消息同时被 web 用户（UI 提示）和 agent（MCP 文本）看到，统一用**中性双读风格**，三要素：**结论 + 建议动作 + 禁止事项（针对重试）**。

| 场景 | 文案方向 |
|------|---------|
| 规则 block 403 | "项目规则不允许从「进行中」流转到「已完成」…请用 get_project 查看允许的流转规则，或联系项目管理员调整规则；不要以相同参数重试。" |
| 权限 403 | "当前账户无此操作权限。请联系项目管理员在项目中授权；不要重试相同请求。" |
| Wiki 409 冲突 | "需重新读取最新内容后重试"——**已是范本**，保持 |

改造点：规则引擎拒绝分支（docs/16 §4）、权限 403 统一出口、高频 4xx。前端按 status code 处理，无硬编码文案匹配。

### 4.3 与 A8 的闭环

agent 读到引导后仍重试 → blocked 日志累积 → A8 告警通知人"纠正 prompt"（docs/14 §6.5）。错误消息是现场教学，A8 是兜底告警，skill §5 段是事前预防，三层呼应。

---

## 5. Skill 体系

### 5.1 单一事实源与双消费

skill 文件（`mcp-adapter/skills/*.md`）是**唯一事实源**，两处消费同一批文件：

1. **mcp-adapter 构建期 `include_str!` 嵌入** → prompts 下发（§6.2）；
2. **后端构建期 `include_str!` 嵌入** → `GET /api/v1/agent-skills` 只读接口（`backend/src/modules/agent_skills/handlers.rs:24-59`）→ 产品内置帮助页（API Key 管理页现场的"Agent 接入指南"，**两个页签**：① 接入配置——顶部「MCP Adapter（手动调用）/ `projecty`（自动执行）」**二选一**，选前者出「装适配器 → 配客户端 → 领规范」，选后者把第 2 步换成「装 `projecty`」并多出第 5 步「运行 `projecty` 配规则」（内部文档）；② 角色技能包——通用组（`instructions` + `global-rules`）固定在前、角色组五份在后，每份可摊开正文、一键复制）。**页签 ② 之前只写在文档里**：`listAgentSkills()` 没有任何调用点，第 2 步让人「粘技能包」而界面上没有可粘的东西——2026-11-14 补上，同时方式一多一步「③ 给它一份规范」直接跳过去。归组不能省：`instructions` / `global-rules` 与五个角色并列会被读成「第七、第八份角色」。⚠️ 走「自动执行」这条路时，「配客户端」那一步**不用手工粘**：`projecty` 界面能直接把 `projecty` MCP server 写进客户端的配置文件（内部文档）。

文件布局：

```
mcp-adapter/skills/
├── README.md            # 索引 + 使用方法
├── instructions.md      # 7 条硬约束 —— initialize 注入，同时由 /agent-skills 下发供复制
├── global-rules.md      # 接入导航（全员必读）——约束在 instructions，这里只讲从哪开始
├── role-product.md      # 产品
├── role-pm.md           # 项目负责人
├── role-eng-manager.md  # 研发经理
├── role-dev.md          # 研发
└── role-qa.md           # QA
```

每个 skill 文件头部带 frontmatter（name / description），供 prompts/list 生成元数据。`instructions.md` 只被 initialize 与 `/agent-skills` 消费，**不进 prompts 列表**——同一份内容走两条 MCP 通道就是重复。

### 5.2 角色划分与场景→工具映射

角色按**职能**划分（与系统 RBAC manager/member/viewer 解耦，权限归 RBAC 管）；写文档是全员通用能力，wiki 工具对所有角色开放。工具清单是**指导性"场景→工具映射"**（什么场景用什么），不写"禁止使用其他工具"——可见性收敛归 v3（§7）、权限强制归 RBAC。

| 角色 Skill | 高频场景 → 工具 |
|-----------|----------------|
| 产品 `role-product` | 写 PRD → wiki 系列；分阶段 → create_task_chain / list_task_chain_templates；定规则 → transition_rules 系列；定字段 → custom_fields 系列；定节点 → create_milestone / list_milestones |
| 项目负责人 `role-pm` | 建任务 → propose_decomposition / create_task / create_subtask；排期流转 → transition_task；看进度 → get_project_summary / search_tasks / export_tasks；讨论 → comment_task；写周报 → wiki 系列 |
| 研发经理 `role-eng-manager` | 技术方案 → wiki 系列；拆 Epic → create_subtask / create_task_chain；依赖协调 → add_task_dependency / search_tasks(blocked)；复盘 → get_project_efficiency |
| 研发 `role-dev` | 看我的活 → me / search_tasks(assignee)；接任务推进 → get_task / transition_task；录工时 → set_work_log；讨论 → comment_task；写技术文档 → wiki 系列 |
| QA `role-qa` | 提 bug → create_subtask（挂在执行验证任务下，不建独立主任务）；验证关闭 → transition_task / comment_task；看质量 → get_project_efficiency；写测试报告 → wiki 系列 |

**全员通用场景：关注与我相关的通知**——assigned / review_requested / mentioned / commented / status_changed / risk_alert 六类站内通知是 agent 发现"该做什么"的入口；工具为 list_notifications / mark_notification_read / mark_all_notifications_read。**这条指的是路，不是硬约束**，所以 2026-11-04 从 global-rules 铁律里收掉，写进 `list_notifications` 自己的描述（「想知道该做什么从这里开始」）+ 各角色开工工作流。

### 5.3 Skill 骨架（五段，所有角色同一套）

1. **职责与边界**：管三件、不管三件，末尾一句权限门槛（这件事要什么角色，没有就停手报告）。写协作惯例，不写权限禁令；
2. **判断标准**：全部锚在产品对象上——任务、交接单、里程碑、状态类别、父任务。锚在工具名上的判据会随 adapter 迭代失效，而 `include_str!` 编进二进制，改参数名不触发编译错误；
3. **标准流程**：只写动作和顺序。全篇唯一保留的参数是 `expected_updated_at`，因为不传直接 409，删了流程跑不通；
4. **场景索引**：全篇唯一集中出现工具名的表；
5. **项目约定占位符**：`{{project_key}}`、`{{文档目录}}` 等，用户不填时 agent 会先问人类。

不再写「失败与拦截处理」整节：被拒之后怎么做归 global-rules 第二条和工具自己的描述，角色文件再写一遍是第三份。也不写 few-shot 示例：示例必须带参数名，那是最大的一处漂移面。

---

## 6. MCP 原生分发

实现：`mcp-adapter/src/main.rs`（JSON-RPC 分发 :105-132）+ `prompts.rs`。

### 6.1 initialize instructions（主通道）

initialize 响应带 `instructions` 字段（协议原生字段，主流 client 注入 system prompt），内容为 7 条硬约束：取值与版本号不猜且 409 重读再改、被拦不换参数重试也不换工具绕、改他人任务高危字段先留言并认「待审批」、列表分页别拿来累加、先按角色取规范、写文档只用 Markdown 原生语义、共享字段只写团队需要知道的、本机路径与本地历史等私有上下文不写进云端。

正文的唯一真源是 `mcp-adapter/skills/instructions.md`，`prompts::instructions()` 编译期 `include_str!` 进来再剥 frontmatter；同一个文件还挂在 `/agent-skills` 下，供「接入指南」展示与复制。**不另写一份 Rust 常量**：手动粘贴的客户端收不到 initialize，只能靠复制，而两份文本一旦不一致，任何一端都不会报错——2026-11-14 之前就是这样，铁律只存在于 Rust 里，粘贴党拿到的是空。

⚠️ **只放硬约束（不照做就会被后端拒 / 会写错对象），且只放工具描述里没有的**。字段名、必填、取值枚举这些属于**各工具自己的描述**（`tools.rs`），铁律不再复述——2026-11-14 收掉五条纯重复（Wiki `base_version`、`import_tasks` 先 `dry_run`、评审人默认值、改前先读带 `expected_updated_at`、改任务的「待审批」细则），它们本来就在对应工具的描述里，且带着字段名和取值，比铁律版更准。同一件事写两版，模型两边都看到只会挑一版执行：2026-11-04 那句「要全量明细用 `export_tasks`」被内置助手每轮调用一次，而工具自己那句「CSV 不进上下文」明说了用不上。

三层各有其位，写的时候先问「这句话只对这一个工具成立吗」：

| 层 | 装什么 | 例子 |
|---|---|---|
| `instructions.md` | 跨所有工具成立的硬约束 | 取值不猜、409 重读再改、被拒不换参数重试、分页别累加、共享字段不写本地私有信息 |
| 工具的**参数**描述 | 这个参数自己的契约，模型看 schema 就能拿到 | `expected_updated_at`：先 `get_task` 读到的 `updated_at` 原样回传；`page_size`：默认 30 |
| 工具的**正文** | 只对这个工具成立的事 | 谁有权限、门槛有几道、同族工具怎么选、字段语义 |

2026-11-14 按这个分层过了两遍工具描述，88 条从 15738 字降到 13517 字：第一遍清正文里复述铁律的段落（乐观锁 5 处、「勿以相同参数重试」5 处、分页套话 9 处）；第二遍清正文与参数描述打架的地方——`milestone_id/period_ids` 的取值来源在正文写 3 遍而参数里本来就有、`assignee_id/reviewer_id` 怎么查人从正文挪进参数描述、看板列的 `project_key/status_id` 来源同理。**参数描述一律保留**：它跟 schema 一起走，客户端就算不理 `instructions` 也不会丢契约。

第二遍还补齐了参数侧的洞：38 个参数描述是空的（`sp("")`，`project_key` / `task_key` / `title` 这类），模型只能从正文猜；`transition_task` 的门槛少写了一道（进「评审中」还要求任务上有评审人）；`create_transition_rule` / `update_transition_rule` 的 `from_category` / `to_category` 枚举漏了后端支持的 `canceled`；两处指向不存在或指向过窄工具的错指针（`update_profile` 是后端 handler 名；`add_project_member` 让普通成员去调超管专用的 `list_users`）。

测试 `tool_descriptions_do_not_restate_the_cross_tool_rules` 盯着那四个句式不许回流。

⚠️ **2026-11-03 查实并修好一个断口**：这一段以前**只有外部客户端收到** —— rig-rmcp 只把 MCP 工具包成 `DynamicTool`，**不读 `instructions`**，agentd 也没自己取 ⇒ 朴捷自己的内置助手连上这条 server 后，10 条铁律一个字都没进它的系统提示（撞上 409 / 缺 `expected_updated_at` 才知道规矩）。现在 `connect_mcp_server` 从握手信息里取回来，拼在系统提示中「## 「<server>」的使用说明（这条 MCP server 自己给的，只管它自己那些工具）」一段（`agentd/src/assistant/mod.rs`）；server 没写就一段都不拼。

### 6.2 prompts 能力

capabilities 声明 `prompts: { listChanged: false }`（`mcp-adapter/src/prompts.rs:32-57`）：

| 方法 | 行为 |
|------|------|
| `prompts/list` | 返回 6 个 prompt：5 个角色（`role-product` / `role-pm` / `role-eng-manager` / `role-dev` / `role-qa`，元数据来自 frontmatter）+ 1 个 `global-rules`（接入导航：认项目和身份、按身份选角色、标准之外怎么办）；arguments 声明 `project_key`（可选）。名字必须与文件 frontmatter 的 `name` 一致——铁律第 5 条按 `global-rules` 指路，这里曾叫 `onboarding`，指过去取不到 |
| `prompts/get(name, arguments)` | 返回对应 skill 全文（`messages: [{ role: "user", content: { type: "text", text } }]`）；传了 `project_key` 则替换正文占位符 |

**如实预期**：prompts 是可发现性机制，各 client 支持度不一；**instructions 才是注入主通道**，所以全局铁律放 instructions、角色细节放 prompts，两层内容不互相依赖。

---

## 7. mcp-adapter 工程要点

| 项 | 现状 | 说明 |
|----|------|------|
| 连接池 | `ApiClient` 持有单个 `reqwest::Client`（client.rs:58-97，构建一次，内部 Arc + 连接池 + TLS context）；main.rs 启动时创建一次存入 `McpApp`，整个 stdio 会话 Arc 共享 | 所有请求经统一 `request()`/`get_text()` 复用 |
| JSON-RPC | **手写**（约 100 行），不引入官方 SDK | 决策：MCP SDK 演进太快，手写维护成本更低；协议出现 breaking change 时再适配 |
| 传输 | stdio + Streamable HTTP | stdio 为默认；`--http --http-port` 启动 `POST /mcp` 单端点，会话与多 Agent 身份隔离见 [18-Agent 治理与 MCP 接入](./18-Agent治理与MCP接入.md) §3 |
| 能力接口 | 无 `GET /agent/capabilities` | v3 渐进式披露的前置（§8） |

---

## 8. 后续设计：v3 tools/list 按账号权限渐进式披露

**问题**：`tools/list` 把全部工具全量吐给所有 agent，与 API Key 对应账号的实际权限无关。viewer 账号的 agent 也能看到 create_task，调用才被 RBAC 403 打回——可见能力与实际能力脱节，既干扰选工具，又制造无谓的拦截与告警。

**方案**（不新增任何角色/字段概念，纯用账号已有 RBAC）：

1. **工具 → 能力位映射表**：后端常量，复用现有 RBAC 判定函数，不建第二套权限体系；
2. **能力位计算**：账号在某能力上有权限 ⟺ 是 super_admin，或在**至少一个项目**里拥有该能力（披露按并集；具体调用仍按目标项目做现有 RBAC 校验，兜底不变）；
3. **披露链路**：mcp-adapter 收到 `tools/list` 时调后端轻量接口（扩展 `me` 响应或新增 `GET /agent/capabilities`）拿能力位集合，本地过滤后返回；stdio 会话进程内缓存一次（权限变化重连生效）；
4. **调用兜底不变**：越过披露直接 `tools/call` 越权工具，仍被 RBAC 403 拦截，走现有三要素文案 + A8 + 审计——披露是体验层，强制层不动；
5. **连带收益**：skill 的"场景→工具映射"与 agent 实际可见工具天然一致；prompts/帮助页可按能力位只推荐用得上的 skill。

**启动条件**：真实用户出现"viewer/外部协作账号的 agent 乱试写工具"的声音再启动；启动时顺带评估项目级公约（管理员在项目设置填约定，instructions/帮助页下发时合并进占位符）。

---

## 9. 已决策不做的项

| 项 | 原因 |
|----|------|
| 禁止性工具白名单（提示词层） | tools/list 返回全部工具，提示词禁止与实际能力矛盾；真正的收敛由 v3 在协议层落实 |
| 按系统角色（RBAC）映射 skill 角色 | skill 按职能角色划分，权限归 RBAC 管，两套不耦合 |
| "文档管理员"角色 | 现实中无此岗位，写文档是全员能力 |
| MCP 官方 SDK | 演进太快，手写 JSON-RPC 维护成本更低 |
| request_source 差异化错误文案 | 错误消息统一中性双读，不按来源出不同文案 |
