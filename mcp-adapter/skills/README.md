# Projecty 角色技能包（Skills）

Agent 操作 Projecty 的完整技能包：接入指南（网站「系统设置 → API Key → Agent 接入指南」）+ 接入导航（global-rules）+ 角色工作流（role-*）。工具全量暴露是 agent 选错工具的最大根源——角色 skill 用「职责边界 + 判断标准 + 场景索引」告诉 agent 这类活该按什么标准做、什么场景用哪个工具，并按标准流程一次做对。

## 索引

| 文件 | 适用角色 | 核心职责 |
|---|---|---|
| [instructions.md](instructions.md) | **所有角色必读** | 5 条硬约束：取值与版本号不猜、被拦不换参数重试也不绕、高危变更先留言并认「待审批」、分页别累加、先取角色规范。MCP 连接时自动注入，同时由 `/agent-skills` 下发供复制 |
| [global-rules.md](global-rules.md) | **所有角色必读** | 接入导航：先认项目和身份、按身份取一份角色规范、标准之外怎么办。约束在 `instructions.md`，参数契约在各工具自己的描述里 |
| [role-product.md](role-product.md) | 产品 | 写 PRD、按交付物分阶段、定项目怎么运转（状态类别/流转规则/自定义字段/里程碑，需项目 manager 权限） |
| [role-pm.md](role-pm.md) | 项目负责人 | 把交付物拆成执行单元、派活、跟进度、写周报 |
| [role-eng-manager.md](role-eng-manager.md) | 研发经理 | 技术方案、Epic 拆任务、依赖协调、技术债管理、迭代复盘 |
| [role-dev.md](role-dev.md) | 研发 | 接任务、推进状态、录工时、写技术文档 |
| [role-qa.md](role-qa.md) | QA | 提 bug、验证任务、跟踪质量、写测试报告 |

写文档（Wiki）是全员通用能力，各角色 skill 均含文档场景。

## 使用方法

### 方式一：产品内「Agent 接入指南」（推荐）

网站「系统设置 → API Key → Agent 接入指南」：MCP 各客户端配置步骤 + 以下全部 skill 在线查看与一键复制。

### 方式二：复制粘贴到 agent 的规则文件（所有客户端通用）

把 `instructions.md` + `global-rules.md` 全文 + 对应角色 skill 全文，粘贴到客户端的 system prompt / 规则文件。第一份是每次连接自动注入的那 5 条铁律，手动粘贴的客户端收不到 initialize，必须自己带上：

| 客户端 | 粘贴位置 |
|---|---|
| Claude Desktop | Project → Settings → Custom Instructions |
| Cursor | 项目根目录 `.cursor/rules/projecty.mdc`（或 `.cursorrules`） |
| Windsurf | 项目根目录 `.windsurfrules` |
| 其他 | 各自的 system prompt / instructions 配置项 |

### 方式三：MCP prompts 获取（客户端支持时）

projecty-mcp 通过 MCP `prompts` 能力下发这些 skill：

- `prompts/list`：列出 5 个角色 prompt + 1 个 `global-rules`（接入导航），均可传可选参数 `project_key` 填充项目约定占位符；
- `prompts/get(name, { project_key })`：返回 skill 全文，`{{project_key}}` 等占位符会被替换。

`instructions.md` 不在这个列表里——它走 initialize 的 `instructions` 字段自动注入，再放进 prompts 就是同一份内容两条通道。

支持 prompts 的客户端（如 Claude Desktop 以 slash command 呈现）可直接选用；不支持的客户端用方式一/二即可——initialize 的 `instructions` 已自动注入硬约束，不依赖 prompts 被调用。

### 自定义

skill 文件中的 `{{...}}` 是项目约定占位符。复制后按团队实际约定填写（阶段划分、初始状态名、完成定义、bug 模板等），未约定的条目 agent 会先问人类。自定义时沿用骨架：职责与边界 → 判断标准 → 标准流程 → 场景索引 → 项目约定。
