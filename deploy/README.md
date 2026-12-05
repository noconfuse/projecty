# 部署

需要 Docker Engine 与 Docker Compose v2 插件。

## 一键部署（不需要克隆仓库）

```bash
curl -fsSL https://raw.githubusercontent.com/noconfuse/projecty/main/deploy/install.sh \
  | bash -s -- --image --with-demo
```

脚本会把 `compose.yml`、`seed.sh`、`seed/` 等部署文件下载到当前目录的 `projecty-deploy/`（可用 `PROJECTY_DEPLOY_DIR` 指定其他位置），然后照常安装。重复执行就是重新部署/升级，已有的 `.env` 不会被覆盖，端口被本项目的旧容器占用时会自动重建而不是报错。

| 变量 | 说明 |
| --- | --- |
| `PROJECTY_REPO` / `PROJECTY_REF` | 改从其他仓库或分支拉取部署文件，默认 `noconfuse/projecty` / `main` |

免克隆模式只支持 `--image`；源码部署需要完整仓库。已有部署改从本目录管理时，把原来的 `.env` 复制进来，否则新生成的数据库密码和旧数据卷对不上。

## 两种方式

```bash
# 源码部署：从当前仓库构建镜像
./install.sh --source

# 镜像部署：拉取 GHCR 镜像（默认 ghcr.io/noconfuse/projecty:latest）
./install.sh --image
./install.sh --image --tag v1.0.0

# 指定宿主机端口（默认 28080）
./install.sh --image --port 8080
```

安装脚本会：

1. 生成 `.env`（随机数据库密码、JWT_SECRET、管理员密码，权限 600）
2. 启动 PostgreSQL 与后端（单镜像，前端静态资源由后端托管）
3. 等待 `/healthz` 就绪，幂等创建管理员
4. 打印访问地址与管理账号

已有 `.env` 时脚本直接复用，不覆盖配置（`--port` 除外：会更新其中的 `PROJECTY_BACKEND_PORT`）。

不用 Compose 的裸容器部署（`docker run`）见仓库根目录 [README](../README.md#裸镜像部署不用-compose)。

## 演示数据

默认**不灌**任何数据。需要时：

```bash
./install.sh --source --with-demo   # 首次部署并灌入
./install.sh --with-demo            # 已有环境补灌
./seed.sh                           # 也可以单独执行
```

`--with-demo` 会随机生成演示账号口令并写入 `.env` 的 `PROJECTY_DEMO_PASSWORD`，同时填充 `PROJECTY_DEMO_ACCOUNTS` 供登录页演示面板使用。种子脚本幂等，可重复执行。

## 配置

复制 [.env.example](./.env.example) 为 `.env` 并修改，或直接让 `install.sh` 生成。常用项：

| 变量 | 说明 |
| --- | --- |
| `PROJECTY_BACKEND_PORT` | 宿主机端口，默认 28080（也可用 `--port` 指定） |
| `POSTGRES_PASSWORD` / `JWT_SECRET` | 安装时随机生成 |
| `PROJECTY_BACKEND_IMAGE` | 镜像部署使用的镜像地址 |
| `ACCESS_TOKEN_TTL_SECONDS` / `REFRESH_TOKEN_TTL_SECONDS` | 令牌有效期，默认 1800 / 1209600 秒 |
| `PROJECTY_GC_DRY_RUN` | 附件回收演习模式，默认 1（只记录不删除） |

## 运维

```bash
docker compose -f compose.yml ps
docker compose -f compose.yml logs -f backend
docker compose -f compose.yml down          # 停止，保留数据
docker compose -f compose.yml down -v       # 停止并删除数据卷（不可恢复）
```

数据卷为 `projecty-postgres`（数据库）与 `projecty-uploads`（附件）。
