# projecty-mcp

Projecty 的 MCP 插件，让 AI Agent 能操作 Projecty 项目管理系统。

## 安装

下载对应平台的二进制，放到用户可写的 `~/.projecty/bin/`。

| 平台 | 文件名 |
|---|---|
| macOS Apple Silicon (M 系列) | `projecty-mcp-darwin-arm64` |
| macOS Intel | `projecty-mcp-darwin-amd64` |
| Windows x64 | `projecty-mcp-windows-amd64.exe` |
| Linux x86_64 | `projecty-mcp-linux-amd64` |

⚠️ 没有 Linux ARM64 —— 如果 Agent 跑在 ARM 的 Linux 服务器或容器里，请联系维护者获取对应版本。

```bash
# macOS Apple Silicon 示例
mkdir -p ~/.projecty/bin
curl -fL https://download.url/projecty-mcp-darwin-arm64 -o ~/.projecty/bin/projecty-mcp
chmod +x ~/.projecty/bin/projecty-mcp
```

装进**用户目录**（而不是系统目录）：适配器每次被客户端拉起时会自检版本并原地替换自己
（`src/selfupdate.rs`），系统目录既需要提权、也换不了。接入指南在 macOS / Linux 上给的配置
走一层 `/bin/sh`，用 `$HOME` 指向这份真实文件，客户端不用知道你的家目录绝对路径。

## 获取 API Key

1. 登录 Projecty
2. 左侧栏 → 系统 → API Key → 创建
3. 复制明文——**只显示这一次，丢了就只能重建**

## 配置到 Agent 客户端

### Claude Desktop

编辑 `~/Library/Application Support/Claude/claude_desktop_config.json`：

```json
{
  "mcpServers": {
    "projecty": {
      "command": "/bin/sh",
      "args": ["-c", "exec \"$HOME/.projecty/bin/projecty-mcp\" \"$@\"", "--"],
      "env": {
        "PROJECTY_API_URL": "https://projecty.your-company.com",
        "PROJECTY_API_KEY": "proj_abc123def456..."
      }
    }
  }
}
```

重启 Claude Desktop 生效。

### Cursor

编辑 `~/.cursor/mcp.json`：

```json
{
  "mcpServers": {
    "projecty": {
      "command": "/bin/sh",
      "args": ["-c", "exec \"$HOME/.projecty/bin/projecty-mcp\" \"$@\"", "--"],
      "env": {
        "PROJECTY_API_URL": "https://projecty.your-company.com",
        "PROJECTY_API_KEY": "proj_abc123def456..."
      }
    }
  }
}
```

重启 Cursor 生效。

### OpenCode

编辑 `~/.config/opencode/opencode.jsonc`（或同目录的 `opencode.json`）：

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "projecty": {
      "type": "local",
      "command": ["/bin/sh", "-c", "exec \"$HOME/.projecty/bin/projecty-mcp\" \"$@\"", "--"],
      "environment": {
        "PROJECTY_API_URL": "https://projecty.your-company.com",
        "PROJECTY_API_KEY": "proj_abc123def456..."
      }
    }
  }
}
```

重启 OpenCode 生效。

⚠️ 顶层键是 `mcp`（**不是** `mcpServers`）；`command` 是**数组**，环境变量键叫 `environment`。

### Windsurf

编辑 `~/.codeium/windsurf/mcp_config.json`：

```json
{
  "mcpServers": {
    "projecty": {
      "command": "/bin/sh",
      "args": ["-c", "exec \"$HOME/.projecty/bin/projecty-mcp\" \"$@\"", "--"],
      "env": {
        "PROJECTY_API_URL": "https://projecty.your-company.com",
        "PROJECTY_API_KEY": "proj_abc123def456..."
      }
    }
  }
}
```

重启 Windsurf 生效。

## 角色技能包（Skills）

工具越多，agent 越容易选错、被规则拦截后原地重试。把对应角色的操作规范交给 agent，问题大幅减少：

| Skill | 适用角色 |
|---|---|
| [skills/global-rules.md](skills/global-rules.md) | 所有角色必读（全局铁律） |
| [skills/role-pm.md](skills/role-pm.md) | 项目负责人（PM/PO） |
| [skills/role-dev.md](skills/role-dev.md) | 研发 |
| [skills/role-qa.md](skills/role-qa.md) | QA |

用法与各客户端粘贴位置见 [skills/README.md](skills/README.md)；支持 MCP prompts 的客户端也可以直接通过 `prompts/list` / `prompts/get` 获取。

## Tools 列表

### 账户与项目

| Tool | 说明 |
|---|---|
| `me` | 获取当前账户信息 |
| `list_users` | 用户列表 |
| `list_projects` | 列出可访问的所有项目 |
| `get_project` | 项目详情（含状态列表） |
| `create_project` | 创建新项目 |
| `add_project_member` | 添加项目成员（manager/member/viewer） |
| `get_project_summary` | 项目统计概览（任务数/状态分布/完成率/工时） |

### 任务

| Tool | 说明 |
|---|---|
| `create_task` | 创建主任务（可设时间、优先级） |
| `create_subtask` | 创建子任务 |
| `get_task` | 任务详情 |
| `update_task` | 修改任务字段 |
| `transition_task` | 流转任务状态（主任务进出「评审中」需交接单填齐） |
| `search_tasks` | 跨项目搜索任务 |
| `list_comments` | 任务评论列表 |
| `comment_task` | 添加评论 |
| `list_task_dependencies` | 列出任务依赖关系 |
| `add_task_dependency` | 添加前置依赖 |
| `remove_task_dependency` | 移除依赖 |
| `list_handovers` | 交接单轮次（第几轮 / 单据文档 / 是否已评审） |
| `create_handover` | 新建本轮交接单（主任务交付-评审） |
| `delete_handover` | 删除最新一轮交接单 |
| `list_task_attachments` | 列出任务附件（id / 文件名 / 大小 / 上传人） |
| `download_task_attachment` | 下载附件到本地磁盘（默认 ~/Downloads，内容不进上下文） |
| `upload_task_attachment` | 上传本机文件为任务附件（分片续传，单文件 ≤50MB） |

### 通知与工时

| Tool | 说明 |
|---|---|
| `list_notifications` | 站内通知列表（默认未读） |
| `mark_notification_read` | 标记通知已读 |
| `mark_all_notifications_read` | 全部通知标记已读 |
| `list_work_logs` | 工时记录列表（可按项目/用户/日期筛选） |
| `set_work_log` | 录入工时 |

### 模板、自定义字段与导入导出

| Tool | 说明 |
|---|---|
| `list_project_templates` | 项目模板列表 |
| `create_project_from_template` | 从模板创建项目 |
| `list_custom_fields` | 项目自定义字段定义 |
| `set_task_custom_fields` | 设置任务自定义字段值 |
| `export_tasks` | 导出任务为 CSV |

### Wiki 文档

| Tool | 说明 |
|---|---|
| `wiki_list` | 列出项目下的 Wiki 文档 |
| `wiki_get` | 文档元信息（不含正文） |
| `wiki_create` | 创建 Wiki 文档（可选初始 Markdown） |
| `wiki_read_content` | 读取正文（纯 Markdown）及当前版本号 |
| `wiki_write_content` | 整篇覆盖写入，`base_version` 乐观锁（冲突返回 409） |
| `wiki_update_title` | 修改文档标题 |
| `wiki_search` | 全文搜索 Wiki（标题+正文，可按项目限定） |
| `search_all` | 全局搜索：项目/任务/用户/部门 + Wiki 全文，分组返回（任务/项目只回关键字段） |
| `wiki_list_versions` | 版本历史列表 |
| `wiki_get_version` | 读取历史版本正文（Markdown） |
| `wiki_create_bookmark` | 为当前内容创建书签快照 |
| `wiki_restore_version` | 回滚到指定历史版本（版本号 +1） |

> Wiki 写入遵循「读 → 改 → 带 base_version 写」的乐观锁流程；重要修改前建议先 `wiki_create_bookmark`。

## 常见问题

| 现象 | 解决 |
|---|---|
| `command not found` | 用绝对路径，或确认二进制已 `chmod +x` 且在 PATH 中 |
| `401 Unauthorized` | API Key 错/已吊销/账号停用 → 重新生成 |
| `connection refused` | 检查 PROJECTY_API_URL 和网络 |
| `403 Forbidden` | 账号权限不足 → 让管理员提升角色或换 Key |

## 启动参数

```bash
projecty-mcp --help

OPTIONS:
  --api-url <API_URL>    Projecty API base URL [env: PROJECTY_API_URL] [default: http://localhost:8080]
  --api-key <API_KEY>    API Key [env: PROJECTY_API_KEY]
```

API Key 建议用环境变量，避免被写入 shell history。
