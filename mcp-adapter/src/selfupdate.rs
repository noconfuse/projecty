//! 启动自更新：客户端每次拉起本进程时，在后台比对服务端版本，落后就原地替换自己。
//!
//! 为什么更新放在**适配器自己**身上：只接 MCP 的用户没有常驻进程、也没有我们的界面，
//! 我们能保证的唯一时机就是「客户端把它拉起来」。
//!
//! 替换只影响**下一次**被拉起 —— 当前进程已经把旧代码映射进内存，正在跑的会话、
//! 正在进行的工具调用完全不受影响。任何失败都只记一条 stderr 日志，绝不影响 MCP 会话。

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, anyhow, bail};

use crate::VERSION;

/// 后台自检一次。调用方不 await，也永远拿不到错误 —— 更新失败不是错误。
pub fn spawn(api_url: &str) {
    // 本地 `cargo build` 出来的没有真实版本号，和谁比都没意义。
    if VERSION == "dev" {
        return;
    }
    let base = api_url.trim().trim_end_matches('/').to_owned();
    tokio::spawn(async move {
        if let Err(e) = run(&base).await {
            tracing::warn!(error = %e, "MCP 插件自更新失败（继续使用当前版本）");
        }
    });
}

async fn run(base: &str) -> Result<()> {
    let exe = real_exe()?;
    let dir = exe.parent().context("取不到安装目录")?.to_path_buf();
    cleanup_leftovers(&dir);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;

    let remote = remote_version(&client, base).await?;
    // 后端是开发构建（`cargo run`）时没有正式版本可言，不参与比对。
    if remote.version.is_empty() || remote.version == "dev" {
        return Ok(());
    }
    if compare_versions(VERSION, &remote.version) != Ordering::Less {
        return Ok(());
    }

    let plat = platform().context("当前平台没有对应的 MCP 插件")?;
    let url = format!("{base}/api/v1/agent-skills/mcp-adapter?platform={plat}");
    let bytes = client
        .get(&url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .with_context(|| format!("下载 {url} 失败"))?
        .error_for_status()
        .with_context(|| format!("下载 {url} 失败"))?
        .bytes()
        .await?;
    if bytes.is_empty() {
        bail!("服务器返回了空文件");
    }

    // 替换前核对 sha256（发布侧更新清单约定）。版本接口的老响应没有 platforms 字段 ——
    // 那种服务器跳过校验（老后端 + 新适配器只会短暂共存于跳版升级途中）；
    // 新后端一定带，一旦带上了就对不齐就拒绝：校验失败保留旧文件、本次调用照常完成。
    if let Some(expected) = remote.platforms.as_ref().and_then(|p| p.get(plat)) {
        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        hasher.update(&bytes);
        let actual = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if actual != *expected {
            bail!("下载内容 sha256 与版本接口不符（接口 {} / 实际 {}），保留当前版本", expected, actual);
        }
    }

    // 临时文件必须和目标**同目录**：rename 只有同一个文件系统上才是原子的。
    let tmp = dir.join(format!(".projecty-mcp.new.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    std::fs::write(&tmp, &bytes)
        .with_context(|| format!("写入 {} 失败（安装目录不可写？）", tmp.display()))?;
    set_exec(&tmp)?;
    replace(&tmp, &exe)?;

    tracing::info!(from = VERSION, to = %remote.version, "MCP 插件已更新，下次启动生效");
    Ok(())
}

/// 自身真正的文件 —— 解析一次软链：接受用户自己做的别名，但替换的永远是真实文件。
fn real_exe() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("取不到自身路径")?;
    Ok(std::fs::canonicalize(&exe).unwrap_or(exe))
}

/// 版本接口的响应。`platforms` 是新增字段（发布侧更新清单约定）：各平台二进制的 sha256。
/// 老后端没有这个字段 → Option::None，替换前跳过校验（跳版升级途中的短暂状态）。
#[derive(serde::Deserialize)]
struct RemoteVersion {
    version: String,
    #[serde(default)]
    platforms: Option<std::collections::HashMap<String, String>>,
}

async fn remote_version(client: &reqwest::Client, base: &str) -> Result<RemoteVersion> {
    let url = format!("{base}/api/v1/agent-skills/mcp-adapter/version");
    let v: serde_json::Value = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("请求 {url} 失败"))?
        .error_for_status()
        .with_context(|| format!("请求 {url} 失败"))?
        .json()
        .await
        .with_context(|| format!("解析 {url} 失败"))?;
    let data = v.get("data").ok_or_else(|| anyhow!("版本接口没有 data 字段"))?;
    let version = data
        .get("version")
        .and_then(|s| s.as_str())
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("版本接口没有 version 字段"))?;
    let platforms = data
        .get("platforms")
        .and_then(|p| serde_json::from_value::<std::collections::HashMap<String, String>>(p.clone()).ok());
    Ok(RemoteVersion { version, platforms })
}

fn replace(tmp: &Path, exe: &Path) -> Result<()> {
    // Windows：运行中的 exe 不能覆盖，但**可以改名**。先把它挪开，再把新的放到原位；
    // 旧文件被文件锁占着删不掉也无妨 —— 下次启动的 cleanup 会收拾。
    if cfg!(target_os = "windows") {
        let old = exe.with_file_name(format!("projecty-mcp.old.{}", std::process::id()));
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).context("挪开旧文件失败")?;
        if let Err(e) = std::fs::rename(tmp, exe) {
            let _ = std::fs::rename(&old, exe);
            return Err(e).context("放回新文件失败");
        }
        let _ = std::fs::remove_file(&old);
        return Ok(());
    }
    // macOS / Linux：替换正在运行的文件是安全的 —— 老进程继续持有旧 inode。
    std::fs::rename(tmp, exe).with_context(|| format!("覆盖 {} 失败", exe.display()))
}

/// 清掉上一次更新留下的半成品。一小时内的 `.new` 不碰 —— 那可能是**另一个**
/// 客户端实例正在下载（同一目录并发启动时各用各的 pid 后缀）。
fn cleanup_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_old = name.starts_with("projecty-mcp.old.");
        let is_stale_new = name.starts_with(".projecty-mcp.new.")
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > Duration::from_secs(3600));
        if is_old || is_stale_new {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn set_exec(p: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("chmod {} 失败", p.display()))?;
    }
    #[cfg(not(unix))]
    let _ = p;
    Ok(())
}

/// 本平台下载地址里的名字 —— 与后端 `serve_platform_binary`、接入指南同一个口径。
fn platform() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("darwin-arm64")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("darwin-amd64")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("windows-amd64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-amd64")
    } else {
        None
    }
}

/// 比较两个版本号的先后顺序：可选 `v` 前缀 + 点号分隔的数字段，段数不同时缺的按 0 算。
/// ⚠️ 不能用字符串比：`"v2026.10.2" > "v2026.10.12"`，段级比较才对。
fn compare_versions(a: &str, b: &str) -> Ordering {
    let a = segments(a);
    let b = segments(b);
    for i in 0..a.len().max(b.len()) {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        match av.cmp(&bv) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

fn segments(s: &str) -> Vec<u64> {
    s.trim_start_matches('v')
        .split('.')
        .filter_map(|seg| seg.trim().parse::<u64>().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_is_segment_wise() {
        assert_eq!(compare_versions("v2026.10.12", "v2026.10.2"), Ordering::Greater);
        assert_eq!(compare_versions("v2026.10.2", "v2026.10.12"), Ordering::Less);
        assert_eq!(compare_versions("v2026.10.12", "v2026.10.12"), Ordering::Equal);
        // 段数不同：缺的按 0 算 ⇒ `v2026.10` == `v2026.10.0`。
        assert_eq!(compare_versions("v2026.10", "v2026.10.0"), Ordering::Equal);
        // `dev` 解析不出数字段 ⇒ 最旧。
        assert_eq!(compare_versions("dev", "v2026.10.1"), Ordering::Less);
    }
}
