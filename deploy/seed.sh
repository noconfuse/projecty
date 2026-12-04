#!/usr/bin/env bash
# 灌入 5 个演示场景（幂等，可重复执行）。默认不随安装执行，由 ./install.sh --with-demo 调用。
set -euo pipefail
cd "$(cd "$(dirname "$0")" && pwd)"

env_value() {
  [ -f .env ] || return 0
  sed -n "s/^$1=//p" .env | tail -1
}

PORT="$(env_value PROJECTY_BACKEND_PORT)"; PORT="${PORT:-28080}"
ADMIN_ACCOUNT="$(env_value ADMIN_ACCOUNT)"; ADMIN_ACCOUNT="${ADMIN_ACCOUNT:-admin}"
ADMIN_PASSWORD="$(env_value ADMIN_PASSWORD)"

[ -n "$ADMIN_PASSWORD" ] || {
  echo "错误：.env 里没有 ADMIN_PASSWORD，无法灌入演示数据。" >&2
  exit 1
}

command -v python3 >/dev/null 2>&1 || {
  echo "错误：未找到 python3。演示数据脚本只依赖 Python 3.8+ 标准库。" >&2
  exit 1
}

export PROJECTY_API_BASE="${PROJECTY_API_BASE:-http://127.0.0.1:${PORT}}"
export ADMIN_ACCOUNT ADMIN_PASSWORD
export PROJECTY_DEMO_PASSWORD="${PROJECTY_DEMO_PASSWORD:-$(env_value PROJECTY_DEMO_PASSWORD)}"

echo "==> 灌入演示数据 API=${PROJECTY_API_BASE} admin=${ADMIN_ACCOUNT}"
python3 ./seed/seed_demo.py --scene all
