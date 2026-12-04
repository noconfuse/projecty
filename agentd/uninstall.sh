#!/bin/sh
# 朴捷（Projecty）MCP 插件 —— 卸载。
#
#   curl -fsSL http://<你的服务器>/api/v1/agent-skills/uninstall.sh | sh
#
#   只预览、不真删：PROJECTY_DRY_RUN=1 ... | sh
#
# 只删 MCP 插件及其自更新临时文件。AI 客户端配置文件是用户自己的（可能有手改），
# 脚本不擅自改，末尾列出还挂着 projecty 条目的文件，照着删即可。

set -u

step() { printf '\n==> %s\n' "$*"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '    ⚠️  %s\n' "$*"; }

DRY=0
[ "${PROJECTY_DRY_RUN:-0}" = "1" ] && DRY=1
[ "$DRY" = "1" ] && warn 'dry-run：只列出会删什么，不动文件'

# ---- 0. 平台与目录 ----
os="$(uname -s)"
arch="$(uname -m)"
case "$os" in
  Darwin) : ;;
  Linux)  : ;;
  MINGW*|MSYS*|CYGWIN*) : ;;
  *) printf '✗ 不支持的系统：%s\n' "$os" >&2; exit 1 ;;
esac

home="${HOME:-}"
[ -z "$home" ] && home="${USERPROFILE:-}"
if [ -z "$home" ] || [ "$home" = "." ]; then
  printf '✗ 拿不到用户主目录（HOME / USERPROFILE 都为空），拒绝卸载。\n' >&2
  exit 1
fi
BIN_DIR="${PROJECTY_BIN_DIR:-$home/.projecty/bin}"

step "检查安装位置"
info "平台：$os / $arch"
info "二进制目录：$BIN_DIR"

# ---- 删除函数 ----
# 只接受明确路径；绝不把目录整个传进来（bin 里可能还有别的程序）。
rm_file() {
  [ -e "$1" ] || [ -L "$1" ] || return 0
  if [ "$DRY" = "1" ]; then info "[dry-run] 删除 $1"; return 0; fi
  if rm -f -- "$1" 2>/dev/null; then info "已删除 $1"; else warn "删不掉 $1（被占用或没权限），关闭相关客户端后重试"; fi
}

# ---- 1. 程序文件（逐文件删，绝不删整个 bin 目录）----
step "删除程序文件"
rm_file "$BIN_DIR/projecty-mcp"
rm_file "$BIN_DIR/projecty-mcp.exe"
# MCP 自更新临时文件
for f in "$BIN_DIR"/.projecty-mcp.new.*; do
  [ -e "$f" ] || [ -L "$f" ] || continue
  rm_file "$f"
done

# ---- 2. 还挂着 projecty 条目的客户端配置：只报告，不擅自改 ----
step "检查 AI 客户端配置"
found=0
for f in \
  "$home/.claude.json" \
  "$home/.codex/config.toml" \
  "$home/.cursor/mcp.json" \
  "$home/.cursor/cli-config.json" \
  "$home/.pi/agent/mcp.json" \
  "$home/.qwen/settings.json" \
  "$home/.kimi-code/mcp.json" \
  "$home/.codeium/windsurf/mcp_config.json" \
  "$home/.workbuddy-ai/mcp.json" \
  "$home/.config/Claude/claude_desktop_config.json" \
  "$home/Library/Application Support/Claude/claude_desktop_config.json"
do
  if [ -f "$f" ] && grep -qi 'projecty' "$f" 2>/dev/null; then
    info "还有 projecty 条目：$f（自行删掉那一条）"
    found=1
  fi
done
if [ -n "${APPDATA:-}" ]; then
  f="$APPDATA/Claude/claude_desktop_config.json"
  if [ -f "$f" ] && grep -qi 'projecty' "$f" 2>/dev/null; then
    info "还有 projecty 条目：$f（自行删掉那一条）"
    found=1
  fi
fi
[ "$found" = "0" ] && info '没发现还挂着 projecty 的客户端配置'

# ---- 3. 收尾 ----
step "卸载完成"
cat <<EOF
  已删：MCP 插件
  保留：AI 客户端配置（按上面的提示自行删掉 projecty 条目）
EOF
