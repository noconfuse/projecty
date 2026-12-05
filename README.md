# 朴捷网站端（Projecty Website）

朴捷（Projecty）是项目管理工作台，本仓库包含 Web 工作台、后端 API 与 MCP 适配器。

技术栈：Rust + Axum + SeaORM + PostgreSQL 后端，SvelteKit 前端，Docker Compose 一键部署。

在线体验：https://pj.deerblock.cn/landing

## 核心功能

- **组织与权限**：部门父子层级、用户多部门归属、项目多负责人、跨部门成员授权
- **项目与任务**：项目 / 子任务两层结构，看板 / 列表 / 时间线 / 日历多视图，任务依赖与阻塞链
- **阶段与里程碑**：阶段用任务链表达（需求→方案→研发→测试），里程碑独立刻度，三者正交
- **阶段门管控**：规则引擎声明"什么时候不允许流转"，交接单模板举证"凭什么允许流转"
- **文档与模板**：全局共享文档模板、行业骨架包（软件研发 / 政企验收 / NPI 试产）
- **AI Agent 接入**：独立开源的 MCP 适配器，Claude / Cursor / Codex 等客户端可直接读写项目
- **操作审计**：全量逻辑删除（回收站可恢复）、操作日志查询与导出、异常告警

## 设计理念

四条产品决策基线（详见 [docs/22](docs/22-设计理念与实体构成.md)）：

1. **阶段 = 任务，不是看板列** —— 看板列只承载通用生命周期（待处理 / 进行中 / 评审中 / 已完成），业务阶段的演进用任务链表达。阶段有工作内容、有责任人、有先后顺序，是"事"不是"状态"。

2. **迭代 / 阶段 / 里程碑三正交** —— 迭代回答"排在哪段时间"（时间盒），阶段回答"走到哪一步"（演进路径），里程碑回答"到什么时间点算达成什么"（节点刻度）。三者互不从属，数据模型本身就是正交性的证据。

3. **阶段门 = 规则 + 交接单** —— "什么情况下不允许流转"用规则引擎声明，"凭什么允许流转"用交接单举证。流程管控诉求先进规则引擎，不在代码里写死特殊分支。

4. **文档模板全局共享，沉淀骨架不沉淀数据** —— 模板是全公司共享的起手式，行业模板包沉淀的是结构骨架（四列、阶段链、评审门槛、角色矩阵）。

## 为什么用朴捷

- **数据自控**：私有部署，不做多租户 SaaS，你的数据不出你的服务器
- **永久免费**：Apache-2.0，无授权证书、无功能 gate、无用户数限制
- **AI 原生**：MCP 适配器让 AI 客户端成为项目的一等公民，不是事后贴的 API

## 本仓库包含什么

| 目录 | 内容 |
| --- | --- |
| `backend/` | Rust / Axum API，业务模块在 `src/modules/`，含 `entity/`、`migrations/` |
| `frontend/` | SvelteKit 网站前端 |
| `mcp-adapter/` | 独立开源的 MCP 适配器（`projecty-mcp` 二进制） |
| `deploy/` | 源码 / 镜像部署（Docker Compose）、裸容器部署说明与演示种子数据 |
| `docs/` | 产品与设计文档 |
| `agentd/` | 安装 / 卸载脚本 |

不包含桌面助手源码与发布流程，网站端只分发 MCP 插件。

## 本地开发

```bash
# Rust 后端
cargo check -p projecty-api -p projecty-mcp
cargo test -p projecty-api

# 网站前端
cd frontend && npm install && npm run dev
```

## 部署

### 一键部署（无需克隆）

```bash
curl -fsSL https://raw.githubusercontent.com/noconfuse/projecty/main/deploy/install.sh \
  | bash -s -- --image
```

部署文件下载到当前目录的 `projecty-deploy/`，再执行安装；加 `--with-demo` 灌入演示数据，`--port 8080` 改端口。重复执行即升级，`.env` 不会被覆盖。

### Docker Compose（推荐）

需要 Docker 与 Compose 插件：

```bash
# 源码部署：本地构建镜像并启动
./deploy/install.sh --source

# 镜像部署：拉取 GHCR 镜像并启动
./deploy/install.sh --image

# 指定宿主机端口（默认 28080）
./deploy/install.sh --image --port 8080
```

默认**不灌**演示数据；需要时加 `--with-demo`（演示口令安装时随机生成并打印）。
配置写入 `deploy/.env`，容器定义见 `deploy/compose.yml`，详细说明见 [deploy/README.md](deploy/README.md)。

### 裸镜像部署（不用 Compose）

适合已有 PostgreSQL、或要把容器接进现有编排（Kubernetes / Nomad 等）的场景。镜像内已含前端静态产物，容器对外只暴露 `8080`。

```bash
docker network create projecty-net

# 1) PostgreSQL（已有可跳过，改用你自己的连接串）
docker run -d --name projecty-postgres --network projecty-net \
  -e POSTGRES_DB=projecty \
  -e POSTGRES_USER=projecty \
  -e POSTGRES_PASSWORD='替换成强密码' \
  -v projecty-pgdata:/var/lib/postgresql/data \
  postgres:16-alpine

# 2) 朴捷（首次启动自动执行数据库迁移）
docker run -d --name projecty --network projecty-net \
  -p 8080:8080 \
  -e DATABASE_URL='postgres://projecty:替换成强密码@projecty-postgres:5432/projecty' \
  -e JWT_SECRET="$(openssl rand -hex 32)" \
  -e JWT_ISSUER=projecty \
  -e PROJECTY_BIND_HOST=0.0.0.0 \
  -e PROJECTY_BIND_PORT=8080 \
  -v projecty-uploads:/var/lib/projecty/uploads \
  ghcr.io/noconfuse/projecty:latest

# 3) 创建管理员 + 健康检查
docker exec projecty projecty-api admin create --account admin --password '替换成登录密码'
curl -fsS http://127.0.0.1:8080/healthz
```

必填环境变量只有 `DATABASE_URL` 和 `JWT_SECRET`（缺失会启动失败）。常用可选变量：`JWT_ISSUER`、`ACCESS_TOKEN_TTL_SECONDS`、`REFRESH_TOKEN_TTL_SECONDS`、`PROJECTY_GC_DRY_RUN`。
附件落在容器内 `/var/lib/projecty/uploads`，**务必挂卷**，否则容器重建会丢附件。

`./build.sh` 仅用于手动构建本地镜像（后端 + 前端静态产物），日常部署不需要它。

## 文档

- [docs/01 产品边界与总体决策](docs/01-产品边界与总体决策.md) —— 定位、规模、非目标
- [docs/22 设计理念与实体构成](docs/22-设计理念与实体构成.md) —— 四条理念基线与反模式清单
- [docs/README.md](docs/README.md) —— 全部设计文档索引

## 许可

Apache License 2.0，见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。

Copyright 2026 Projecty.
