#Requires -Version 5.1
<#
  朴捷（Projecty）MCP 插件 Windows 一键安装 / 升级。

  用法（Windows PowerShell 5.1+ / PowerShell 7）：
      irm https://<your-server>/api/v1/agent-skills/mcp/install.ps1 | iex

  只装 projecty-mcp（MCP 插件），装到 %USERPROFILE%\.projecty\bin。
  服务器地址由服务端按请求注入；占位符没被替换（在仓库里直接跑本文件）会提示怎么填。

  若把本脚本保存到文件再执行，请存成 UTF-8 with BOM；推荐直接 irm | iex，不涉及编码。
#>

$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch { }
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Base = $env:PROJECTY_BASE
if (-not $Base) { $Base = '__PROJECTY_BASE__' }

function Step($msg) { Write-Host ''; Write-Host "==> $msg" -ForegroundColor Cyan }
function Info($msg) { Write-Host "    $msg" }
function Warn($msg) { Write-Host "    [警告] $msg" -ForegroundColor Yellow }
function Die($msg) { Write-Host ''; Write-Host "x $msg" -ForegroundColor Red; exit 1 }

# 地址必须带协议头。判据只认 ://，不拿会被服务端替换的那段字面量做比较。
if ($Base -notmatch '://') {
  Die "没有服务器地址，无法安装 MCP 插件。`n`n    `$env:PROJECTY_BASE='http://192.168.1.10:28080'"
}

$HomeDir = $env:USERPROFILE
if (-not $HomeDir) { $HomeDir = $HOME }
if (-not $HomeDir) { Die '拿不到用户目录（USERPROFILE / HOME 都为空）。' }
$BinDir = Join-Path $HomeDir '.projecty\bin'

Step '检查运行环境'
Info '平台：windows-amd64'
Info "安装目录：$BinDir"

try { New-Item -ItemType Directory -Path $BinDir -Force | Out-Null }
catch { Die "创建 $BinDir 失败：$($_.Exception.Message)" }

function Fetch($url, $dst) {
  $tmp = "$dst.part"
  try {
    Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing -ErrorAction Stop
    if (-not (Test-Path -LiteralPath $tmp) -or (Get-Item -LiteralPath $tmp).Length -eq 0) {
      throw '下载到的文件是空的'
    }
    Move-Item -LiteralPath $tmp -Destination $dst -Force -ErrorAction Stop
  } catch {
    Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
    throw "下载失败：$url`n    $($_.Exception.Message)"
  }
}

function Install-Binary($url, $target) {
  # 先删再下：就地覆盖正被占用的 exe 会失败，而且旧文件的扩展属性会留下来。
  if (Test-Path -LiteralPath $target) {
    try { Remove-Item -LiteralPath $target -Force -ErrorAction Stop }
    catch { Die "无法覆盖 $target —— 可能插件还在使用中，关闭相关客户端后再试。`n    $($_.Exception.Message)" }
  }
  try { Fetch $url $target }
  catch { Die $_.Exception.Message }
  Info "已安装 $target"
}

Step "连接服务器 $Base"
try {
  Invoke-WebRequest -Uri "$Base/healthz" -UseBasicParsing -TimeoutSec 10 -ErrorAction Stop | Out-Null
} catch {
  Warn '健康检查没通过 —— 仍会尝试下载（服务器可能只是没开 /healthz）'
}

# ── 1. MCP 插件（无条件覆盖）────────────────────────────────────────
Step '安装 MCP 插件（覆盖已有版本）'
Install-Binary "$Base/api/v1/agent-skills/mcp-adapter?platform=windows-amd64" (Join-Path $BinDir 'projecty-mcp.exe')

# ── 2. 收尾 ─────────────────────────────────────────────────────────
Write-Host ''
Write-Host '────────────────────────────────────────────────────────────'
Write-Host ' 安装完成'
Write-Host ''
Write-Host "  MCP 插件 $BinDir\projecty-mcp.exe"
Write-Host ''
Write-Host ' 下一步：把这一条填进你的 AI 客户端配置：'
Write-Host ''
Write-Host "   command = `"$BinDir\projecty-mcp.exe`""
Write-Host "   env     = PROJECTY_API_URL=$Base  PROJECTY_API_KEY=proj_你的Key"
Write-Host '────────────────────────────────────────────────────────────'
