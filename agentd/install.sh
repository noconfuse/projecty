#!/usr/bin/env bash
# 朴捷（Projecty）MCP 插件一键安装 / 升级。
#
#   curl -fsSL http://<你的服务器>/api/v1/agent-skills/mcp/install.sh | sh
#
# 设计目标：
#   1. 一条命令、无人工步骤、零提权 —— 文件装在用户可写的 ~/.projecty/bin/。
#   2. 幂等 —— 重复执行只做覆盖升级。
#   3. 失败要看得懂 —— 每一步失败都说清「哪里不对 + 怎么办」。
#
# 只装 projecty-mcp（MCP 插件）：版本必须与服务器一致，客户端每次拉起时自检版本、
# 原地替换自己（见 mcp-adapter/src/selfupdate.rs）。服务器地址由后端按请求 Host 注入；
# 占位符没被替换（在仓库里直接跑本文件）会提示怎么填。

set -eu

BASE="${PROJECTY_BASE:-__PROJECTY_BASE__}"
BASE="${BASE%/}"

step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '\033[33m    ⚠️  %s\033[0m\n' "$*"; }
die()  { printf '\n\033[31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

# 地址必须带协议头。判据只认 `://`，不拿会被后端替换的那段字面量做比较。
case "$BASE" in
  *://*) : ;;
  *)
    die "没有服务器地址，无法安装 MCP 插件。用法：

    PROJECTY_BASE=http://<你的服务器地址> sh install.sh"
    ;;
esac

# ── 0. 平台探测 ────────────────────────────────────────────────────
step "检查运行环境"

os="$(uname -s)"
arch="$(uname -m)"
# Windows 上的可执行文件必须带 `.exe`：CreateProcess 找不到就自己补这个后缀。
EXE=""
case "$os" in
  Darwin)
    case "$arch" in
      arm64|aarch64) PLATFORM="darwin-arm64" ;;
      x86_64)        PLATFORM="darwin-amd64" ;;
      *) die "不支持的 macOS 架构：$arch" ;;
    esac
    ;;
  Linux)
    case "$arch" in
      x86_64|amd64) PLATFORM="linux-amd64" ;;
      *) die "不支持的 Linux 架构：$arch（目前只提供 linux-amd64）" ;;
    esac
    ;;
  MINGW*|MSYS*|CYGWIN*)
    PLATFORM="windows-amd64"
    EXE=".exe"
    ;;
  *)
    die "不支持的系统：$os。Windows 请在 Git Bash 里跑本脚本。" ;;
esac
info "平台：$PLATFORM"
info "安装目录：$HOME/.projecty/bin"

if command -v curl >/dev/null 2>&1; then
  # 去掉 -s 让用户看到下载进度条 —— 几 MB 二进制静默下载容易被误以为卡住。
  fetch() { curl -fL --progress-bar "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -T 30 -O "$2" "$1"; }
else
  die "需要 curl 或 wget 之一。"
fi

# ── 1. 连通性 ──────────────────────────────────────────────────────
step "连接服务器 $BASE"
if command -v curl >/dev/null 2>&1; then
  curl -fsS --max-time 10 "$BASE/healthz" >/dev/null 2>&1 \
    || warn "健康检查没通过 —— 仍会尝试下载（服务器可能只是没开 /healthz）"
else
  wget -q -T 10 -O /dev/null "$BASE/healthz" 2>/dev/null \
    || warn "健康检查没通过 —— 仍会尝试下载"
fi

# ⚠️ 先 rm 再下：`curl -o` / `cp` 是**就地截断**写入，会保留旧文件的扩展属性。
#    如果上一份是浏览器下载的、带 com.apple.quarantine，覆盖之后 Gatekeeper 仍然会
#    静默杀掉进程（退出码 137、零输出），看起来极像「程序自己有 bug」。
tmp="$(mktemp)" || die "无法创建临时文件"
trap 'rm -f "$tmp"' EXIT INT TERM

# ── 2. 安装 / 覆盖 MCP 插件 ──────────────────────────────────────────
# ⚠️ 装在用户目录、**不提权**：它得能原地替换自己（客户端每次拉起时自检更新）。
step "安装 MCP 插件（覆盖已有版本）"
MCP_BIN_DIR="$HOME/.projecty/bin"
mkdir -p "$MCP_BIN_DIR" || die "创建 $MCP_BIN_DIR 失败"
mcp_url="$BASE/api/v1/agent-skills/mcp-adapter?platform=$PLATFORM"
fetch "$mcp_url" "$tmp" || die "下载 MCP 插件失败：
    $mcp_url"
[ -s "$tmp" ] || die "下载到的 MCP 插件是空文件。"
# ⚠️ Windows 上**必须带 `.exe`**：没有后缀的文件 `CreateProcess` 起不来，客户端里
#    那条 `command` 就指向一个「打不开的东西」。两种名字都先删 —— 早期版本装成过没后缀的。
rm -f "$MCP_BIN_DIR/projecty-mcp" "$MCP_BIN_DIR/projecty-mcp.exe"
cp "$tmp" "$MCP_BIN_DIR/projecty-mcp$EXE"
chmod 755 "$MCP_BIN_DIR/projecty-mcp$EXE"
info "已覆盖 $MCP_BIN_DIR/projecty-mcp$EXE"

# 客户端配置里写真实文件的绝对路径（没有系统目录软链）：各平台的 command 都指到这儿。
MCP_CONFIG_PATH="$MCP_BIN_DIR/projecty-mcp$EXE"

# macOS：清掉可能的隔离属性（本地 ad-hoc 签名 + 网络下载的组合会被 Gatekeeper 拦）
if [ "$os" = "Darwin" ] && command -v xattr >/dev/null 2>&1; then
  xattr -d com.apple.quarantine "$MCP_CONFIG_PATH" 2>/dev/null || true
fi

# ── 3. 收尾 ────────────────────────────────────────────────────────
printf '\n────────────────────────────────────────────────────────────\n'
printf ' 安装完成\n\n'
printf '  MCP 插件 %s\n\n' "$MCP_CONFIG_PATH"
printf ' 下一步：把这一条填进你的 AI 客户端配置：\n\n'
printf '   command = "%s"\n' "$MCP_CONFIG_PATH"
printf '   env     = PROJECTY_API_URL=%s  PROJECTY_API_KEY=proj_你的Key\n\n' "$BASE"
printf ' 插件每次随客户端启动自己核对版本、原地替换自己 —— 不用再回来重装。\n'
printf '────────────────────────────────────────────────────────────\n'
