#!/usr/bin/env bash
# 朴捷（Projecty）一键部署脚本。
#
# 用法：
#   ./install.sh                       # 源码部署：本地构建镜像并启动（需完整仓库）
#   ./install.sh --image                # 镜像部署：拉取 GHCR 镜像并启动
#   ./install.sh --image --tag v1.0.0   # 指定镜像 tag
#   ./install.sh --image --port 8080    # 指定宿主机端口（默认 28080）
#   ./install.sh --image --with-demo    # 额外灌入演示数据（默认不灌）
#   ./install.sh --with-demo            # 已有环境补灌演示数据
#
# 免克隆执行（镜像部署，文件下载到 ./projecty-deploy）：
#   curl -fsSL https://raw.githubusercontent.com/noconfuse/projecty/main/deploy/install.sh \
#     | bash -s -- --image --with-demo
#
# 所有配置写入部署目录下的 .env；已存在则复用，不覆盖（--port 会更新其中的端口）。
set -euo pipefail

usage() {
  if [ -n "$SCRIPT_DIR" ] && [ -f "$SCRIPT_DIR/install.sh" ]; then
    sed -n '2,16p' "$SCRIPT_DIR/install.sh" | sed 's/^# \{0,1\}//'
  else
    echo "用法：install.sh [--source|--image] [--tag TAG] [--port PORT] [--with-demo]"
  fi
}

SCRIPT_SRC="${BASH_SOURCE[0]:-}"
if [ -n "$SCRIPT_SRC" ] && [ -f "$SCRIPT_SRC" ]; then
  SCRIPT_DIR="$(cd "$(dirname "$SCRIPT_SRC")" && pwd)"
else
  SCRIPT_DIR=""
fi

step()  { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
info()  { printf '    %s\n' "$*"; }
warn()  { printf '\033[33m    ⚠️  %s\033[0m\n' "$*"; }
die()   { printf '\n\033[31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

MODE="source"
TAG="latest"
PORT_ARG=""
WITH_DEMO=0

while [ $# -gt 0 ]; do
  case "$1" in
    --source) MODE="source" ;;
    --image) MODE="image" ;;
    --tag) TAG="${2:?--tag 需要一个值}"; shift ;;
    --port) PORT_ARG="${2:?--port 需要一个值}"; shift ;;
    --with-demo) WITH_DEMO=1 ;;
    -h|--help)
      usage
      exit 0 ;;
    *) die "未知参数：$1（用 --help 查看用法）" ;;
  esac
  shift
done

if [ -n "$PORT_ARG" ]; then
  case "$PORT_ARG" in
    *[!0-9]*) die "--port 需要 1-65535 之间的数字" ;;
  esac
  if [ "$PORT_ARG" -lt 1 ] || [ "$PORT_ARG" -gt 65535 ]; then
    die "--port 需要 1-65535 之间的数字"
  fi
fi

# ── 定位部署目录 ────────────────────────────────────────────────────
# 仓库内直接跑：用脚本所在目录（含 compose.yml）。
# 通过 curl | bash 免克隆执行：把部署所需文件下载到一个固定目录后继续。
if [ -n "$SCRIPT_DIR" ] && [ -f "$SCRIPT_DIR/compose.yml" ]; then
  cd "$SCRIPT_DIR"
else
  [ "$MODE" = "image" ] || die "源码部署需要完整仓库：先 git clone，再执行 ./deploy/install.sh --source"

  DEPLOY_DIR="${PROJECTY_DEPLOY_DIR:-$PWD/projecty-deploy}"
  REPO="${PROJECTY_REPO:-noconfuse/projecty}"
  REF="${PROJECTY_REF:-main}"
  RAW="https://raw.githubusercontent.com/${REPO}/${REF}/deploy"

  fetch() {
    if command -v curl >/dev/null 2>&1; then
      curl -fsSL "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
      wget -qO "$2" "$1"
    else
      die "需要 curl 或 wget 来下载部署文件"
    fi
  }

  step "准备部署文件（${REPO}@${REF}）"
  mkdir -p "$DEPLOY_DIR/seed"
  cd "$DEPLOY_DIR"
  for f in compose.yml seed.sh .env.example seed/seed_demo.py; do
    fetch "$RAW/$f" "$f" || die "下载失败：$RAW/$f（检查网络，或用 PROJECTY_REPO / PROJECTY_REF 指定其他来源）"
    info "已获取 $f"
  done
  info "部署目录：$DEPLOY_DIR"
fi

# ── 0. 前置检查 ────────────────────────────────────────────────────
step "检查运行环境"
command -v docker >/dev/null 2>&1 || die "未找到 docker，请先安装 Docker Engine。"
docker info >/dev/null 2>&1 || die "docker 命令存在但连不上守护进程：
  · 服务没启动：systemctl start docker
  · 当前用户不在 docker 组：sudo usermod -aG docker \$USER（之后重新登录）"

if docker compose version >/dev/null 2>&1; then
  COMPOSE=(docker compose)
elif command -v docker-compose >/dev/null 2>&1; then
  COMPOSE=(docker-compose)
else
  die "未找到 Docker Compose。请安装 compose 插件：apt-get install -y docker-compose-plugin"
fi
info "docker 与 compose 就绪"

rand_hex() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex "$1"
  else
    head -c "$1" /dev/urandom | od -An -tx1 | tr -d ' \n'
  fi
}

rand_password() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -base64 32 | tr -d '/+=' | tr -d 'O0Il' | cut -c1-20
  else
    rand_hex 16 | cut -c1-20
  fi
}

env_value() {
  [ -f .env ] || return 0
  sed -n "s/^$1=//p" .env | tail -1
}

DEMO_ACCOUNTS='pj_pm:祝遥 · 朴捷自研 PM,gov_pm:包正言 · 政企验收·建设方,chg_pm:罗守恒 · 银行变更经理,ra_pm:顾延之 · 器械注册 PM,npi_pm:周启航 · 新品导入 PM'
PORT_DEFAULT=28080
created_admin=""

# ── 1. 准备 .env ───────────────────────────────────────────────────
step "准备配置"
if [ -f .env ]; then
  info ".env 已存在，直接使用（改端口或密码请编辑后重跑）"
  PORT="$(env_value PROJECTY_BACKEND_PORT)"; PORT="${PORT:-$PORT_DEFAULT}"
  if [ -n "$PORT_ARG" ] && [ "$PORT_ARG" != "$PORT" ]; then
    if grep -q '^PROJECTY_BACKEND_PORT=' .env; then
      sed "s/^PROJECTY_BACKEND_PORT=.*/PROJECTY_BACKEND_PORT=${PORT_ARG}/" .env > .env.tmp && mv .env.tmp .env
    else
      printf 'PROJECTY_BACKEND_PORT=%s\n' "$PORT_ARG" >> .env
    fi
    PORT="$PORT_ARG"
    info "已把端口更新为 $PORT"
  fi
  ADMIN_ACCOUNT="$(env_value ADMIN_ACCOUNT)"; ADMIN_ACCOUNT="${ADMIN_ACCOUNT:-admin}"
  ADMIN_PASSWORD="$(env_value ADMIN_PASSWORD)"
  if [ "$WITH_DEMO" -eq 1 ]; then
    DEMO_PASSWORD="$(env_value PROJECTY_DEMO_PASSWORD)"
    [ -n "$DEMO_PASSWORD" ] || DEMO_PASSWORD="$(rand_password)"
    grep -q '^PROJECTY_DEMO_PASSWORD=' .env || printf 'PROJECTY_DEMO_PASSWORD=%s\n' "$DEMO_PASSWORD" >> .env
    grep -q '^PROJECTY_DEMO_ACCOUNTS=' .env || printf 'PROJECTY_DEMO_ACCOUNTS=%s\n' "$DEMO_ACCOUNTS" >> .env
    info "已写入演示账号配置"
  fi
else
  PORT="${PORT_ARG:-$PORT_DEFAULT}"
  ADMIN_ACCOUNT="admin"
  ADMIN_PASSWORD="$(rand_password)"
  DEMO_LINES=""
  if [ "$WITH_DEMO" -eq 1 ]; then
    DEMO_PASSWORD="$(rand_password)"
    DEMO_LINES="PROJECTY_DEMO_PASSWORD=${DEMO_PASSWORD}
PROJECTY_DEMO_ACCOUNTS=${DEMO_ACCOUNTS}"
  fi

  info "生成 .env（随机密钥，只生成这一次）"
  cat > .env <<ENVEOF
# 由 install.sh 于 $(date '+%Y-%m-%d %H:%M:%S') 生成。
# 之后 install.sh 不会再覆盖这个文件；改端口、改密码直接改这里。
# 各项含义见 .env.example。

POSTGRES_DB=projecty
POSTGRES_USER=projecty
POSTGRES_PASSWORD=$(rand_hex 24)

JWT_SECRET=$(rand_hex 32)
JWT_ISSUER=projecty

PROJECTY_BACKEND_PORT=$PORT
PROJECTY_GC_DRY_RUN=1

ADMIN_ACCOUNT=$ADMIN_ACCOUNT
ADMIN_PASSWORD=$ADMIN_PASSWORD
${DEMO_LINES}
ENVEOF
  chmod 600 .env
  info "已写入 .env（权限 600）"
fi

# ── 2. 端口占用预检 ────────────────────────────────────────────────
step "检查端口 $PORT"

port_in_use() {
  command -v ss >/dev/null 2>&1 || return 1
  ss -ltn 2>/dev/null | awk '{print $4}' | grep -qE "[:.]${PORT}\$"
}

# 端口被本项目上一次部署的容器占着不算冲突 —— `up -d` 会重建容器。
# 先按 compose 项目查，再按端口反查镜像（兼容旧部署用了别的项目名）。
own_stack_uses_port() {
  local ids id
  ids="$("${COMPOSE[@]}" -f compose.yml ps -q 2>/dev/null || true)"
  for id in $ids; do
    docker port "$id" 2>/dev/null | grep -qE "[:.]${PORT}\$" && return 0
  done
  docker ps --filter "publish=${PORT}" \
    --format '{{.Image}} {{.Label "com.docker.compose.project"}}' 2>/dev/null \
    | grep -qiE 'projecty' && return 0
  return 1
}

if port_in_use; then
  if own_stack_uses_port; then
    info "端口 $PORT 由本项目容器占用，将重建容器"
  else
    die "端口 $PORT 已被其他程序占用。用 --port 指定其他端口，或改 .env 里的 PROJECTY_BACKEND_PORT 后重跑。"
  fi
else
  info "端口 $PORT 可用"
fi

# ── 3. 启动 ────────────────────────────────────────────────────────
if [ "$MODE" = "source" ]; then
  step "源码部署：构建镜像并启动（首次构建较慢）"
  export PROJECTY_IMAGE_TAG="$TAG"
  "${COMPOSE[@]}" -f compose.yml -f compose.build.yml up -d --build
else
  step "镜像部署：拉取镜像并启动"
  export PROJECTY_BACKEND_IMAGE="${PROJECTY_BACKEND_IMAGE:-ghcr.io/noconfuse/projecty:${TAG}}"
  "${COMPOSE[@]}" -f compose.yml pull
  "${COMPOSE[@]}" -f compose.yml up -d
fi

# ── 4. 等待就绪 ────────────────────────────────────────────────────
step "等待服务就绪"
health_url="http://127.0.0.1:${PORT}/healthz"
ready=0
for _ in $(seq 1 90); do
  if command -v curl >/dev/null 2>&1; then
    curl -fsS --max-time 3 "$health_url" >/dev/null 2>&1 && { ready=1; break; }
  elif command -v wget >/dev/null 2>&1; then
    wget -q -T 3 -O /dev/null "$health_url" 2>/dev/null && { ready=1; break; }
  else
    "${COMPOSE[@]}" -f compose.yml ps 2>/dev/null | grep -q backend && { ready=1; break; }
  fi
  sleep 2
done

if [ "$ready" -ne 1 ]; then
  warn "等待超时，最近 40 行日志："
  "${COMPOSE[@]}" -f compose.yml logs --tail=40 backend || true
  die "服务没能正常启动。"
fi
info "服务已就绪"

# ── 5. 创建管理员（幂等）───────────────────────────────────────────
if [ -n "$ADMIN_PASSWORD" ]; then
  step "确保管理员账号存在"
  if out="$("${COMPOSE[@]}" -f compose.yml exec -T backend projecty-api admin create \
        --account "$ADMIN_ACCOUNT" --password "$ADMIN_PASSWORD" 2>&1)"; then
    info "已创建管理员：$ADMIN_ACCOUNT"
    created_admin="$ADMIN_ACCOUNT"
  elif printf '%s' "$out" | grep -qE '已存在|already exists'; then
    info "管理员 $ADMIN_ACCOUNT 已存在，跳过"
  else
    warn "创建管理员失败（可稍后重试）："
    printf '%s\n' "$out" | sed 's/^/      /'
  fi
fi

# ── 6. 可选：演示数据 ──────────────────────────────────────────────
# 失败**不中断安装**（产品本身已经装好），但必须让「没灌进去」这件事藏不住：
# 以前这里只 warn 一行就继续，收尾还照常打印演示账号和密码，看起来像成功了，
# 结果登录页的演示面板能点、账号却不存在或被退避锁着。
SEED_OK=0
if [ "$WITH_DEMO" -eq 1 ]; then
  step "灌入演示数据（5 个场景，可能需要几分钟）"
  if bash ./seed.sh; then
    SEED_OK=1
  else
    warn "演示数据灌入失败 —— 产品本身已装好，但演示账号现在不可用。"
    printf '      重跑：cd %s && bash ./seed.sh\n' "$PWD"
    printf '      （登录失败退避是后端内存态，若报 429 先 docker compose restart backend）\n'
  fi
fi

# ── 7. 收尾 ────────────────────────────────────────────────────────
server_ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
[ -n "$server_ip" ] || server_ip="<服务器IP>"

printf '\n────────────────────────────────────────────────────────────\n'
printf ' 部署完成\n\n'
printf ' 访问地址   http://%s:%s\n' "$server_ip" "$PORT"
printf ' 管理账号   %s\n' "$ADMIN_ACCOUNT"
if [ -n "$created_admin" ]; then
  printf ' 初始密码   %s\n' "$ADMIN_PASSWORD"
  printf '            （同时写在 .env 里，首次登录后请尽快修改）\n'
else
  printf ' 登录密码   （沿用原有密码；忘记可改 .env 后重跑）\n'
fi
if [ "$WITH_DEMO" -eq 1 ]; then
  if [ "$SEED_OK" -eq 1 ]; then
    printf '\n 演示账号   %s\n' "$DEMO_ACCOUNTS"
    printf ' 演示密码   %s\n' "$(env_value PROJECTY_DEMO_PASSWORD)"
  else
    printf '\n 演示数据   未灌入（上面的 seed 步骤失败了）\n'
    printf '            登录页的演示面板现在点了也登不进去，先重跑：bash ./seed.sh\n'
  fi
fi
printf '────────────────────────────────────────────────────────────\n'
