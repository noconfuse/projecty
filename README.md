# Projecty（朴捷）

助手端 + 网站端共用的单一 workspace。本仓是公开的社区版源码；企业版实现在公开仓之外的私有源码树，构建期通过接缝编入。

- 官网与发布：<https://github.com/noconfuse/projecty>
- 部署说明：[deploy/README.md](deploy/README.md)
- 产品手册：[docs/manual/](docs/manual/)

## 本仓库包含什么

| 目录 | 内容 |
| --- | --- |
| `agentd/` | Rust 桌面端与内置 agent loop（`projecty` 二进制） |
| `agentd/ui-app/` | 助手界面（SvelteKit，构建产物由 `agentd/build.rs` 内嵌） |
| `backend/` | 网站后端 API（`projecty-api`，含 `entity/` `migrations/`） |
| `frontend/` | 网站前端（SvelteKit） |
| `mcp-adapter/` | MCP 适配器 |
| `enterprise/` | 企业版能力接缝（公开仓仅含空 stub 与构建期 `include!` 接缝，不含实现） |
| `deploy/` `scripts/` | 部署与发布脚本 |
| `docs/` | 设计文档 + 产品手册（`docs/manual/`）；助手设计文档在 `docs/agent/` |

## 本地开发

```bash
# 先构建两个前端（Rust 构建脚本会读取 agentd/ui-app/build；网站前端单独构建）
cd agentd/ui-app && npm install && npm run build && cd ../..
cd frontend && npm install && npm run build && cd ..

cargo check --workspace          # 社区版
cargo test --workspace
```

## 构建

社区版可仅凭本仓独立构建，不依赖私有源码树，二进制不含企业版判定逻辑，也没有运行时开关：

```bash
cargo build --workspace
```

企业版（风险判定、处置、出站管控、审计增强）的实现不在本公开仓，由维护者在私有源码树构建后交付给授权客户；构建期通过 `LICENSE` 第 2 节列出的接缝编入，不需要维护两份社区版代码。

## 安装

网站端一键部署见 [deploy/README.md](deploy/README.md)。助手安装命令示例：

```bash
curl -fsSL https://github.com/noconfuse/projecty/releases/latest/download/install.sh \
  | PROJECTY_BASE=http://your-server:8080 sh
```

## 发布

`v*` 版本标签触发 `.github/workflows/release.yml`，在 macOS runner 上交叉编译四平台助手二进制并发布到 GitHub Releases；日常 push / PR 只跑 CI。发布脚本见 `scripts/release.sh`，签名材料由维护者在仓库 Actions 设置中配置（配置名见 workflow）。

## 共享资产

以下文件在本仓库内是实体副本（非软链接），改动时请保持各端一致：

- `agentd/ui-app/src/lib/styles/{tokens,globals,components}.css`
- `agentd/ui-app/src/lib/wiki-render/core.ts`（markdown → 安全 HTML 的唯一内核）
- `agentd/ui-app/src/lib/auditActions.ts`（审计动作中文映射）
- `shared/mcp-adapter/src/tools.rs`（网站端工具清单副本，供穷尽性测试读取）

## 授权

本仓分两类代码，边界见 [LICENSE](LICENSE)：

- **社区代码**：AGPL-3.0 或商业许可，二选一。
- **企业代码**：不在本公开仓分发，位于私有源码树，专有许可，见 [LICENSE-ENTERPRISE](LICENSE-ENTERPRISE)，需单独商业授权；本仓只保留接口声明、空 stub 与构建期接缝。

商标权保留，第三方组件见 [NOTICE](NOTICE)。

## 安全

本地常驻进程，HTTP 服务默认只监听 `127.0.0.1`。漏洞请走私密渠道，见 [SECURITY.md](SECURITY.md)。

## 贡献

欢迎 issue 与 PR。改动提交前请跑：

```bash
cargo test -p projecty-agentd
cd agentd/ui-app && npm run check && npm test
```
