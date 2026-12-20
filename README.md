# Projecty（朴捷）

助手端 + 网站端同仓的单一 workspace。社区版与企业版共用这一套代码，靠 Cargo feature 切换——不再维护 fork 分支手工同步。

- 官网与发布：<https://github.com/noconfuse/projecty>

## 本仓库包含什么

| 目录 | 内容 |
| --- | --- |
| `agentd/` | Rust 桌面端与内置 agent loop（`projecty` 二进制） |
| `agentd/ui-app/` | 助手界面（SvelteKit，构建产物由 `agentd/build.rs` 内嵌） |
| `backend/` | 网站后端 API（`projecty-api`，含 `entity/` `migrations/`） |
| `frontend/` | 网站前端（SvelteKit） |
| `mcp-adapter/` | MCP 适配器 |
| `enterprise/` | 企业版能力接缝（公开仓只有 trait 声明，私有实现构建时注入） |
| `deploy/` `scripts/` | 部署与发布脚本 |
| `docs/` | 网站设计文档 + 产品手册（`docs/manual/`）；助手设计文档在 `docs/agent/` |

## 本地开发

```bash
# 先构建两个前端（Rust 构建脚本会读取 agentd/ui-app/build；网站前端单独构建）
cd agentd/ui-app && npm install && npm run build && cd ../..
cd frontend && npm install && npm run build && cd ..

cargo check --workspace          # 社区版
cargo test --workspace
```

## 社区版 / 企业版双构建

企业功能（风险判定、处置、审计增强）不靠 `if (licensed)` 藏，而是根本不编进社区版二进制：

```bash
cargo build --workspace                              # 社区版：enterprise/ 只有空壳
cargo build -p projecty-agentd -p projecty-api \
  --features enterprise                              # 企业版：启用私有实现接缝
```

企业判定逻辑与社区版代码**同仓维护**，靠 `#[cfg(feature = "enterprise")]` 切换：
社区版二进制物理上不含这些代码。没有独立的私有仓库，也没有运行时开关。

## 打包发布

推送 `v*` 版本标签会触发 `.github/workflows/release.yml`，在 macOS runner 上交叉编译四平台产物并发布到 GitHub Releases；日常 push / PR 不执行发布构建。

首次使用前，在仓库的 **Settings → Secrets and variables → Actions** 配置：

- Secret `UPDATE_SIGNING_KEY_PEM`：完整的 `updates-signing.pem` 私钥内容。
- Variable `PROJECTY_UPDATE_PUBKEY`：与该私钥匹配的 base64 公钥。

```bash
git tag v0.1.0
git push origin v0.1.0
```

也可以在本地运行同一个发布脚本：

```bash
./scripts/release.sh            # 版本号取当天日期
./scripts/release.sh v1.2.0     # 指定版本号
```

脚本会先构建 UI、拉取 OfficeCLI，再交叉编译四平台 `projecty`；本地发布需要 `PROJECTY_UPDATE_PUBKEY`、`~/.projecty/updates-signing.pem` 私钥，以及已登录的 `gh`。

Release 资产包括四平台二进制、`WebView2Loader.dll`、签名清单和安装 / 卸载脚本。安装命令示例：

```bash
curl -fsSL https://github.com/noconfuse/projecty-agent/releases/latest/download/install.sh | PROJECTY_BASE=http://你的服务器:8080 sh
```

## 与网站端共享的资产

拆仓后这些文件不再是软链接，而是本仓库内的实体副本，改动需同步回网站端：

- `agentd/ui-app/src/lib/styles/{tokens,globals,components}.css`
- `agentd/ui-app/src/lib/wiki-render/core.ts`（markdown → 安全 HTML 的唯一内核）
- `agentd/ui-app/src/lib/auditActions.ts`（审计动作中文映射）
- `shared/mcp-adapter/src/tools.rs`（网站端工具清单副本，供穷尽性测试读取）

## 授权

双许可：**AGPL-3.0 或商业许可**，二选一，见 [LICENSE](LICENSE)。商标权保留，第三方组件见 [NOTICE](NOTICE)。

## 安全

本地常驻进程，HTTP 服务默认只监听 `127.0.0.1`。漏洞请走私密渠道，见 [SECURITY.md](SECURITY.md)。

## 贡献

欢迎 issue 与 PR。改动提交前请跑：

```bash
cargo test -p projecty-agentd
cd agentd/ui-app && npm run check && npm test
```
