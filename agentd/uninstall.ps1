#Requires -Version 5.1
<#
  朴捷（Projecty）MCP 插件 —— Windows 原生卸载（PowerShell 5.1+）。

  用法：
      irm https://<your-server>/api/v1/agent-skills/uninstall.ps1 | iex

  只预览、不真删：
      $env:PROJECTY_DRY_RUN='1'; irm ... | iex

  只删 MCP 插件及其自更新临时文件。AI 客户端配置是用户自己的（可能有手改），
  脚本不擅自改，末尾列出还挂着 projecty 条目的文件，照着删即可。
#>

$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch { }
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)

function Step($msg) { Write-Host ''; Write-Host "==> $msg" -ForegroundColor Cyan }
function Info($msg) { Write-Host "    $msg" }
function Warn($msg) { Write-Host "    [警告] $msg" -ForegroundColor Yellow }

$Dry = ($env:PROJECTY_DRY_RUN -eq '1')
if ($Dry) { Warn 'dry-run：只列出会删什么，不动文件' }

$HomeDir = $env:USERPROFILE
if (-not $HomeDir) { $HomeDir = $HOME }
if (-not $HomeDir) { Write-Host 'x 拿不到用户主目录，拒绝卸载。' -ForegroundColor Red; exit 1 }
$BinDir = Join-Path $HomeDir '.projecty\bin'

Step '检查安装位置'
Info "二进制目录：$BinDir"

function Remove-One($path) {
  if (-not (Test-Path -LiteralPath $path)) { return }
  if ($Dry) { Info "[dry-run] 删除 $path"; return }
  try {
    Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction Stop
    Info "已删除 $path"
  } catch {
    Warn "删不掉 $path（被占用或没权限）：$($_.Exception.Message)"
  }
}

# ── 1. 程序文件（逐文件删，绝不删整个 bin 目录：里面可能还有别的程序）───
Step '删除程序文件'
foreach ($name in @('projecty-mcp', 'projecty-mcp.exe')) {
  Remove-One (Join-Path $BinDir $name)
}
# MCP 自更新临时文件
Get-ChildItem -LiteralPath $BinDir -Force -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -like '.projecty-mcp.new.*' } |
  ForEach-Object { Remove-One $_.FullName }

# ── 2. 还挂着 projecty 条目的客户端配置：只报告，不擅自改 ──────────
Step '检查 AI 客户端配置'
$candidates = @(
  (Join-Path $HomeDir '.claude.json'),
  (Join-Path $HomeDir '.codex\config.toml'),
  (Join-Path $HomeDir '.cursor\mcp.json'),
  (Join-Path $HomeDir '.cursor\cli-config.json'),
  (Join-Path $HomeDir '.pi\agent\mcp.json'),
  (Join-Path $HomeDir '.qwen\settings.json'),
  (Join-Path $HomeDir '.kimi-code\mcp.json'),
  (Join-Path $HomeDir '.codeium\windsurf\mcp_config.json'),
  (Join-Path $HomeDir '.workbuddy-ai\mcp.json'),
  (Join-Path $env:APPDATA 'Claude\claude_desktop_config.json')
)
$found = $false
foreach ($f in $candidates) {
  if (-not $f -or -not (Test-Path -LiteralPath $f)) { continue }
  try {
    if (Select-String -LiteralPath $f -Pattern 'projecty' -Quiet -ErrorAction Stop) {
      Info "还有 projecty 条目：$f（自行删掉那一条）"
      $found = $true
    }
  } catch { }
}
if (-not $found) { Info '没发现还挂着 projecty 的客户端配置' }

# ── 3. 收尾 ────────────────────────────────────────────────────────
Step '卸载完成'
Write-Host "  已删：MCP 插件"
Write-Host "  保留：AI 客户端配置（按上面的提示自行删掉 projecty 条目）"
