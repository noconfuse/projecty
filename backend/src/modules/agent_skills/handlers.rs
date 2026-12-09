use crate::http::{
    error::{ApiEnvelope, AppError, success},
    extractors::CurrentUser,
};
use axum::Json;
use axum::extract::Query;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize)]
pub struct AgentSkill {
    /// frontmatter 的 name (如 role-dev)
    name: String,
    /// frontmatter 的 description
    description: String,
    /// 正文 (去掉 frontmatter, 方便一键复制到 agent 规则文件)
    content: String,
}

struct SkillSrc {
    file_stem: &'static str,
    src: &'static str,
}

const SKILL_SRCS: &[SkillSrc] = &[
    // 排第一：手动粘贴的客户端收不到 initialize 的 instructions（协议字段，多数客户端不落地），
    // 这 7 条硬约束只能靠复制。与 MCP 注入共用同一份 md（`prompts::instructions()` 也读它），
    // 不另写一份 Rust 常量 —— 两处文本迟早不一致，而这种不一致没有任何报错。
    SkillSrc {
        file_stem: "instructions",
        src: include_str!("../../../../mcp-adapter/skills/instructions.md"),
    },
    SkillSrc {
        file_stem: "global-rules",
        src: include_str!("../../../../mcp-adapter/skills/global-rules.md"),
    },
    SkillSrc {
        file_stem: "role-pm",
        src: include_str!("../../../../mcp-adapter/skills/role-pm.md"),
    },
    // ⚠️ 这张表是角色技能包的**唯一事实源**：前端角色选择器直接从 /agent-skills 取，
    //    加一个角色只需要在这里加一条 + 放一个 .md。
    //    2026-10-07 的教训：当时 role-eng-manager 只加了前端选项和磁盘上的 .md、
    //    漏加到这里，用户选「研发经理」只拿到 global-rules，角色规范整段缺失，两端都不报错。
    SkillSrc {
        file_stem: "role-eng-manager",
        src: include_str!("../../../../mcp-adapter/skills/role-eng-manager.md"),
    },
    SkillSrc {
        file_stem: "role-dev",
        src: include_str!("../../../../mcp-adapter/skills/role-dev.md"),
    },
    SkillSrc {
        file_stem: "role-product",
        src: include_str!("../../../../mcp-adapter/skills/role-product.md"),
    },
    SkillSrc {
        file_stem: "role-qa",
        src: include_str!("../../../../mcp-adapter/skills/role-qa.md"),
    },
];

/// 解析 frontmatter, 返回 (name, description, 正文)。无 frontmatter 时 name/description 为空、正文为全文。
fn parse(src: &str) -> (String, String, String) {
    let Some(rest) = src.strip_prefix("---\n") else {
        return (String::new(), String::new(), src.to_owned());
    };
    let Some(end) = rest.find("\n---\n") else { return (String::new(), String::new(), src.to_owned()) };
    let mut name = String::new();
    let mut description = String::new();
    for line in rest[..end].lines() {
        if let Some(v) = line.strip_prefix("name:") {
            name = v.trim().to_owned();
        } else if let Some(v) = line.strip_prefix("description:") {
            description = v.trim().to_owned();
        }
    }
    (name, description, rest[end + 5..].trim_start_matches('\n').to_owned())
}

pub async fn list_skills(_u: CurrentUser) -> Json<ApiEnvelope<Vec<AgentSkill>>> {
    let skills = SKILL_SRCS
        .iter()
        .map(|s| {
            let (name, description, content) = parse(s.src);
            AgentSkill {
                name: if name.is_empty() { s.file_stem.to_owned() } else { name },
                description,
                content,
            }
        })
        .collect();
    success(skills)
}

/// 下载 MCP Adapter 二进制。多平台二进制在 Dockerfile 里被 COPY 进
/// /opt/projecty/mcp/bin/（文件名 projecty-mcp-{platform}[.exe]）。
/// 所有人可下载 —— MCP Adapter 本身是请求转发器，完整鉴权靠 API Key 完成。
///
/// Query:
///   platform = darwin-arm64 | darwin-amd64 | windows-amd64 | linux-amd64
///              默认 linux-amd64（向后兼容）。
///
/// 版本无关：用户下载到的 MCP 和当前运行的朴捷后端同一次发布构建编出来的。
#[derive(Deserialize)]
pub(crate) struct McpQuery {
    platform: Option<String>,
}

const MCP_PLATFORMS: &[&str] = &["darwin-arm64", "darwin-amd64", "windows-amd64", "linux-amd64"];
const MCP_DIR: &str = "/opt/projecty/mcp/bin";

/// 安装脚本（`agentd/install.sh`）在**编译期**嵌入，只服务「只装 MCP 插件」。
/// 里边的服务器地址占位符按请求的 Host 替换 —— 插件从本服务器下载。
const AGENTD_INSTALL_SH: &str = include_str!("../../../../agentd/install.sh");

/// Windows 原生安装脚本（`agentd/install.ps1`），同上，只用于 MCP 插件模式。
const AGENTD_INSTALL_PS1: &str = include_str!("../../../../agentd/install.ps1");

/// 卸载脚本（`agentd/uninstall.sh` / `.ps1`）—— 装上去就得能卸干净。
/// 与安装脚本同源、同构：sh 用 `curl | sh`，Windows 用 `irm | iex`，两个平台各一份。
/// 不含 `__PROJECTY_BASE__` 占位符（卸载是纯本地删文件，不连服务器），但仍走同一个
/// render 函数 —— 这样 Content-Type 与安装脚本一致，`irm | iex` 的中文也不会乱码。
const AGENTD_UNINSTALL_SH: &str = include_str!("../../../../agentd/uninstall.sh");
const AGENTD_UNINSTALL_PS1: &str = include_str!("../../../../agentd/uninstall.ps1");

/// 按平台吐 MCP Adapter 二进制。助手二进制已改由 CDN 分发，这里只服务插件。
async fn serve_platform_binary(dir: &str, base_name: &str, what: &str, platform: Option<&str>) -> Result<(StatusCode, HeaderMap, Vec<u8>), AppError> {
    let plat = platform.unwrap_or("linux-amd64");
    if !MCP_PLATFORMS.contains(&plat) {
        return Err(AppError::not_found(format!("未知平台：{}。可选：{}", plat, MCP_PLATFORMS.join(", "))));
    }
    let is_win = plat == "windows-amd64";
    let suffix = if is_win { ".exe" } else { "" };
    // 容器内物理文件名带平台后缀（Dockerfile COPY 的产物），但 Content-Disposition
    // 里统一存成不带后缀的名字 —— 教程和 MCP 配置里的二进制名不用写平台后缀。
    let internal = format!("{}/{}-{}{}", dir, base_name, plat, suffix);
    let download_name = format!("{}{}", base_name, suffix);
    let bytes = tokio::fs::read(&internal).await.map_err(|_| AppError::not_found(format!("此版本未包含 {} for {}", what, plat)))?;
    if bytes.is_empty() {
        return Err(AppError::not_found(format!("此版本未包含 {} for {}", what, plat)));
    }
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    let disposition = format!("attachment; filename=\"{}\"", download_name);
    headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&disposition).unwrap());
    // 版本响应头：客户端自更新状态机（agentd/src/updater.rs）用它做 pending /
    // attempt / 失败计数的版本标识。没这个头的老客户端走 "unknown" 兜底也能换，
    // 但分不清「哪个版本起不来」。与 发布侧更新清单的接口扩展口径一致。
    headers.insert(
        "x-projecty-version",
        HeaderValue::from_static(crate::config::SERVER_VERSION),
    );
    Ok((StatusCode::OK, headers, bytes))
}

/// 一键安装脚本：Unix 是 `curl -fsSL <本端点> | sh`，Windows 是 `irm <本端点> | iex`。
///
/// 这里现在只发 `mcp` 模式（只装 MCP 插件）；助手本体与它的安装入口都在 CDN，
/// 网站端不参与助手分发。同一平台两个入口（sh / ps1）发同一份脚本，避免端点表漂移。
///
/// 服务器地址按**本次请求的 Host** 生成 —— 用户不用手填，我们也不需要
/// 知道自己对外的域名（放在反向代理后面照样对）。
/// sh / ps1 共用这一段：按本次请求的 Host 生成地址，注入模式。
/// Content-Type 分开给 —— `irm | iex` 要靠 `text/plain; charset=utf-8` 才能把中文正确解成字符串。
fn render_install_script_from(
    script: &str,
    headers: &HeaderMap,
    mode: &str,
    content_type: &'static str,
) -> Result<(StatusCode, HeaderMap, String), AppError> {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default().trim().to_owned();
    if host.is_empty() {
        return Err(AppError::bad_request("缺少 Host 头，无法生成安装脚本"));
    }
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| *s == "http" || *s == "https")
        .unwrap_or("http");
    let rendered = script
        .replace("__PROJECTY_BASE__", &format!("{scheme}://{host}"))
        .replace("__PROJECTY_MODE__", mode);
    let mut out = HeaderMap::new();
    out.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    Ok((StatusCode::OK, out, rendered))
}

fn render_install_script(headers: &HeaderMap, mode: &str) -> Result<(StatusCode, HeaderMap, String), AppError> {
    render_install_script_from(AGENTD_INSTALL_SH, headers, mode, "text/x-shellscript; charset=utf-8")
}

fn render_install_ps1(headers: &HeaderMap, mode: &str) -> Result<(StatusCode, HeaderMap, String), AppError> {
    render_install_script_from(AGENTD_INSTALL_PS1, headers, mode, "text/plain; charset=utf-8")
}

/// 只装 MCP 插件 —— 方式一那种用户：给 Claude / Cursor 之类的客户端配上插件就够了，
/// 本机不需要那个常驻的助手。以前这条路上摆的是四行 `mkdir`+`curl`+`chmod`+`sudo ln`，
/// 那是把脚本里的事摊开给人抄。
pub async fn mcp_install_script(headers: HeaderMap) -> Result<impl IntoResponse, AppError> {
    render_install_script(&headers, "mcp")
}

pub async fn mcp_install_ps1(headers: HeaderMap) -> Result<impl IntoResponse, AppError> {
    render_install_ps1(&headers, "mcp")
}

/// 装完整套件 —— 桌面运行器 + Windows 的 WebView2Loader.dll + MCP 插件 + 预填配置 + 桌面入口。
/// `/assistant` 产品页的下载入口给的就是这条：一行命令，地址由后端按本次请求的 Host 注入，
/// 用户不用手填；Windows 缺的 DLL 也由脚本自己拉（见 install.sh L162-176）。
/// 与 `mcp_install_script` 同一份脚本，差别只是模式占位符换成 `all`—— install.sh /
/// install.ps1 头注释里写的 `/api/v1/agent-skills/projecty/install.*` 指的就是这两条。
pub async fn install_script(headers: HeaderMap) -> Result<impl IntoResponse, AppError> {
    render_install_script(&headers, "all")
}

pub async fn install_ps1(headers: HeaderMap) -> Result<impl IntoResponse, AppError> {
    render_install_ps1(&headers, "all")
}

/// 卸载入口：平台各自一份脚本。不区分 all / mcp —— 卸载就是把「我们的东西」全清掉，
/// 只装过插件的人跑它也就是多几步「文件不存在、跳过」，不需要再来一组模式占位符。
pub async fn uninstall_script(headers: HeaderMap) -> Result<impl IntoResponse, AppError> {
    render_install_script_from(AGENTD_UNINSTALL_SH, &headers, "", "text/x-shellscript; charset=utf-8")
}

pub async fn uninstall_ps1(headers: HeaderMap) -> Result<impl IntoResponse, AppError> {
    render_install_script_from(AGENTD_UNINSTALL_PS1, &headers, "", "text/plain; charset=utf-8")
}

pub async fn download_mcp_adapter(Query(q): Query<McpQuery>) -> Result<impl IntoResponse, AppError> {
    // ⚠️ 第三个参数会进**用户可见的 404 文案**（`此版本未包含 {what} for {plat}`，见 :114/:116），
    //    所以用界面上的名字「MCP 插件」，不是内部叫法。
    serve_platform_binary(MCP_DIR, "projecty-mcp", "MCP 插件", q.platform.as_deref()).await
}

/// MCP Adapter 的期望版本。适配器每次被客户端拉起时拿它和本地版本比对，
/// 落后就自己下载新版、原地替换（`mcp-adapter/src/selfupdate.rs`）。
/// 公开可读 —— 内容和二进制一样不含凭据（同 download 的公开理由）。
///
/// `platforms`：各平台二进制的 sha256。新版适配器替换前核对（发布侧更新清单约定），
/// 旧版适配器只读 `version` 字段，向后兼容。
#[derive(Serialize)]
pub(crate) struct McpAdapterVersion {
    version: &'static str,
    #[serde(skip_serializing_if = "std::collections::HashMap::is_empty")]
    platforms: std::collections::HashMap<String, String>,
}

/// 算一个分发文件的 sha256（小写 hex）。文件几 MB，现算毫秒级，不值得做缓存。
async fn file_sha256(path: &str) -> Option<String> {
    use sha2::Digest;
    let bytes = tokio::fs::read(path).await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

pub async fn mcp_adapter_version() -> Json<ApiEnvelope<McpAdapterVersion>> {
    let mut platforms = std::collections::HashMap::new();
    for plat in MCP_PLATFORMS {
        let suffix = if *plat == "windows-amd64" { ".exe" } else { "" };
        let path = format!("{MCP_DIR}/projecty-mcp-{plat}{suffix}");
        if let Some(sha) = file_sha256(&path).await {
            platforms.insert((*plat).to_owned(), sha);
        }
    }
    success(McpAdapterVersion {
        version: crate::config::MCP_ADAPTER_VERSION,
        platforms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 安装脚本发出去时，占位符必须被换成真实地址，且只装 MCP 插件。
    #[test]
    fn install_script_renders_host_and_mcp_only() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("10.0.0.5:28080"));
        let script = render_install_script(&headers, "mcp").unwrap().2;
        assert!(!script.contains("__PROJECTY"), "占位符没被换干净：\n{}", &script[..120]);
        assert!(script.contains("http://10.0.0.5:28080"), "地址没按本次请求的 Host 生成");
        assert!(script.contains("mcp-adapter?platform="), "只装 MCP 插件");
        assert!(!script.contains("cdn.deerblock"), "不应再引用助手 CDN");
    }

    /// all 模式（`/assistant` 产品页那条）要装运行器，且 Windows 自动拉 WebView2Loader.dll；
    /// 地址按本次请求的 Host 注入，占位符不能残留。这是把 all 模式公开成路由后的回归底线。
    #[test]
    fn all_mode_installs_runner_and_dll() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("projecty.example"));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        let sh = render_install_script(&headers, "all").unwrap().2;
        assert!(!sh.contains("__PROJECTY"), "占位符没被换干净：\n{}", &sh[..120]);
        assert!(sh.contains("https://projecty.example"), "地址没按本次请求的 Host 生成");
        assert!(sh.contains("projecty-$PLATFORM"), "all 模式要装桌面运行器");
        assert!(sh.contains("WebView2Loader.dll"), "Windows 自动拉 DLL，不留给用户手找");
    }

    /// Windows 首次安装不能拿「单独建 Key / 选客户端 / 自动监听」吓新用户 —— 那三句
    /// 对应的是旧首配界面；现在的首配只填 Key，自动执行是顶栏「无人值守」开关。
    #[test]
    fn install_scripts_have_no_stale_first_run_advice() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("10.0.0.5:28080"));
        for script in [
            render_install_script(&headers, "all").unwrap().2,
            render_install_ps1(&headers, "all").unwrap().2,
        ] {
            for stale in ["别和 IDE 里那把共用", "选一个本地客户端", "保存后自动开始监听", "保存后运行器自动开始监听"] {
                assert!(!script.contains(stale), "安装提示里还有过时话术：{stale}");
            }
        }
    }

    /// 卸载脚本的安全底线：`bin/` 里混着 OfficeCLI（另一个产品），`~/.projecty/` 下还有
    /// 用户的历史 / 记忆 / 技能。脚本必须逐文件删、绝不整目录端掉，也不能碰 PATH。
    #[test]
    fn uninstall_scripts_never_wipe_user_data() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("10.0.0.5:28080"));
        for script in [
            render_install_script_from(AGENTD_UNINSTALL_SH, &headers, "", "text/x-shellscript; charset=utf-8").unwrap().2,
            render_install_script_from(AGENTD_UNINSTALL_PS1, &headers, "", "text/plain; charset=utf-8").unwrap().2,
        ] {
            // 整目录删除只允许这三个明确的程序子目录，不允许对 ~/.projecty / bin 下手。
            for forbidden in [
                "rm -rf \"$BASE_DIR\"", "rm -rf \"$BIN_DIR\"", "Remove-Item -LiteralPath $BaseDir -Recurse",
                "Remove-Item -LiteralPath $BinDir -Recurse",
            ] {
                assert!(!script.contains(forbidden), "卸载脚本不该整目录删：{forbidden}");
            }
            // 不能改 shell 配置 / PATH。
            for bad in ["> .zshrc", "> .bashrc", "export PATH", "SetEnvironmentVariable"] {
                assert!(!script.contains(bad), "卸载脚本不该动 PATH：{bad}");
            }
            assert!(!script.contains("__PROJECTY"), "占位符没换干净");
        }
        // sh / ps1 都逐文件删 MCP 插件，并有 dry-run。
        let sh = AGENTD_UNINSTALL_SH;
        assert!(sh.contains("rm_file \"$BIN_DIR/projecty-mcp\""), "要删 MCP 插件");
        assert!(sh.contains("PROJECTY_DRY_RUN"), "要有 dry-run");
        let ps1 = AGENTD_UNINSTALL_PS1;
        assert!(ps1.contains("projecty-mcp.exe"), "ps1 要删 MCP 插件");
        assert!(ps1.contains("$env:PROJECTY_DRY_RUN"), "ps1 要有 dry-run");
    }

    /// 卸载端点的 Content-Type 必须和安装端点一致 —— `irm | iex` 靠 utf-8 正确解析中文。
    #[test]
    fn uninstall_endpoints_declare_utf8() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("10.0.0.5:28080"));
        // 直接验渲染函数的 Content-Type（handler 只是它的薄包装）。
        let (_, sh_h, _) = render_install_script_from(AGENTD_UNINSTALL_SH, &headers, "", "text/x-shellscript; charset=utf-8").unwrap();
        let (_, ps_h, _) = render_install_script_from(AGENTD_UNINSTALL_PS1, &headers, "", "text/plain; charset=utf-8").unwrap();
        assert_eq!(sh_h.get(header::CONTENT_TYPE).unwrap().to_str().unwrap(), "text/x-shellscript; charset=utf-8");
        assert_eq!(ps_h.get(header::CONTENT_TYPE).unwrap().to_str().unwrap(), "text/plain; charset=utf-8");
    }

    /// 客户端安装不能有提权分支：两个二进制都落在用户目录，系统目录一旦不可写就该报错，
    /// 而不是 sudo / pkexec / osascript 弹授权框（root 所有的文件也没法自更新）。
    #[test]
    fn install_script_never_escalates() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("10.0.0.5:28080"));
        let script = render_install_script(&headers, "all").unwrap().2;
        let code: Vec<&str> = script
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .collect();
        assert!(
            !code.iter().any(|line| {
                line.contains("sudo")
                    || line.contains("pkexec")
                    || line.contains("osascript")
                    || line.contains("SUDO")
            }),
            "安装脚本里不能有提权命令"
        );
        assert!(
            script.contains(r#"MCP_BIN_DIR="$HOME/.projecty/bin""#),
            "默认落点必须是用户目录"
        );
    }
    /// Windows 安装脚本同样只装 MCP 插件，平台固定 windows-amd64。
    #[test]
    fn ps1_install_script_is_windows_mcp_only() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("10.0.0.5:28080"));
        let script = render_install_ps1(&headers, "mcp").unwrap().2;
        assert!(!script.contains("__PROJECTY"), "占位符没被换干净：\n{}", &script[..120]);
        assert!(script.contains("http://10.0.0.5:28080"), "地址没按本次请求的 Host 生成");
        assert!(script.contains("windows-amd64"), "Windows 脚本应固定用 windows-amd64 平台");
        assert!(!script.contains("| sh"), "Windows 脚本不该再引导用户走 sh");
        assert!(!script.contains("cdn.deerblock"), "不应再引用助手 CDN");
    }

    /// `irm | iex` 要靠 charset=utf-8 才能把脚本里的中文正确解成字符串。
    #[test]
    fn ps1_response_declares_utf8() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("10.0.0.5:28080"));
        let (status, out, _) = render_install_ps1(&headers, "all").unwrap();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(out.get(header::CONTENT_TYPE).unwrap().to_str().unwrap(), "text/plain; charset=utf-8");
    }

    #[test]
    fn all_skills_parse_with_metadata() {        for s in SKILL_SRCS {
            let (name, description, content) = parse(s.src);
            assert_eq!(name, s.file_stem, "{}: frontmatter name 应与文件名一致", s.file_stem);
            assert!(!description.is_empty(), "{}: 缺 description", s.file_stem);
            assert!(content.starts_with("# "), "{}: 正文应以标题开头", s.file_stem);
            assert!(!content.contains("name: "), "{}: 正文不应残留 frontmatter", s.file_stem);
        }
    }

    /// 技能集就是这几个 —— 用**枚举**而不是 `len()` 断言。
    ///
    /// 原来这里写的是 `assert_eq!(SKILL_SRCS.len(), 6)`，只能证明「个数没变」，
    /// 证明不了「集合对不对」。2026-10-07 的 bug 正是钻了这个空子：
    /// `role-eng-manager.md` 明明在磁盘上、前端也在提供，却不在表里，而个数恰好还是 6。
    #[test]
    fn skill_set_is_exactly_the_expected_roles() {
        let have: Vec<&str> = SKILL_SRCS.iter().map(|s| s.file_stem).collect();
        assert_eq!(
            have,
            vec!["instructions", "global-rules", "role-pm", "role-eng-manager", "role-dev", "role-product", "role-qa",],
            "改了技能集就同步更新这条断言"
        );
    }
}
