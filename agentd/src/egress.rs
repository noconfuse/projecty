//! 出站防火墙（docs/07）。
//!
//! 不管 Agent 读到了什么，所有出网请求统一过一道 default-deny 的白名单闸。
//! 入口（密钥识别）是长尾、收不完全；出口（目标地址）是可枚举的、能收得比较紧。
//!
//! # 两条路径
//!
//! - **ACP 外部 agent** / 内置助手的 `run_command`：子进程走 `crate::spawn::cmd_agent` /
//!   `tok_cmd_agent`，env 里注入 `HTTP_PROXY` / `HTTPS_PROXY` 指向本模块起的本地代理。
//!   env 被孙进程继承，整条派生链都落在代理后面。
//! - **内置助手的 `web_fetch`**：`assistant/web.rs` 的 reqwest client 显式配 `.proxy(...)`，
//!   因为那个 client 是 `OnceLock` 缓存的，靠进程 env 来不及（见 docs/07 §4）。
//!
//! # 边界（docs/07 §2）
//!
//! HTTPS 走 CONNECT，只看得到 `host:port`，**看不到 method 和 body**。
//! 所以白名单粒度是域名 + 端口，不是请求方法。DNS 隧道 / ICMP 外带不在防线内。
//!
//! # fail-closed
//!
//! 代理起不来 ⇒ 不启动任何 Agent 工作负载（见 `start` 的调用点），绝不静默降级为直连。

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::{egress_audit, projecty_dir};

/// 本地代理地址（`127.0.0.1:port`）。`start` 成功后写入，`spawn` 注入 env 时读。
static PROXY_URL: OnceLock<String> = OnceLock::new();

/// 运行期策略。代理每笔连接都从这里读一份**快照**再判定 —— 这样「设置→出站」里改
/// 白名单保存后能立即生效，不必重启 agentd（2026-12-20 修）。
///
/// 旧实现把 `Arc<Policy>` 在 `start` 时一次性 move 进代理任务，配置重载只重启连接、
/// 不碰策略 ⇒ 用户在界面加了白名单、点「测试」显示放行，真实流量却仍按旧策略拒绝
/// （Codex 一直 fallback 的隐藏原因之一）。
static LIVE_POLICY: OnceLock<Arc<RwLock<Policy>>> = OnceLock::new();

/// 配置保存 / 重载后调用：按新配置重建策略并替换运行期快照。
/// 没启动过代理（如 `--check`）时是 no-op。
pub fn reload_policy(cfg: &crate::config::Config) {
    let Some(live) = LIVE_POLICY.get() else { return };
    let next = Policy::from_config(cfg);
    match live.write() {
        Ok(mut g) => *g = next,
        Err(e) => *e.into_inner() = next, // 读锁中毒也不能让配置再也改不动
    }
    tracing::info!("出站策略已按新配置热更新");
}

/// 当前**正在生效**的策略快照（供「测试」按钮用）。没启动代理时返回 None。
pub fn current_policy() -> Option<Policy> {
    LIVE_POLICY.get().and_then(|l| match l.read() {
        Ok(g) => Some(g.clone()),
        Err(e) => Some(e.into_inner().clone()),
    })
}

/// 白名单规则。host 通配（`*.example.com`）与 CIDR 二选一。
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct EgressAllow {
    /// 精确域名或 `*.` 通配后缀。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// CIDR，如 `10.0.0.0/8`。命中来源是**目标 IP**（字面量或域名解析结果）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cidr: Option<String>,
    /// 允许的端口。空 = 80 / 443。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<u16>,
}

impl EgressAllow {
    fn allows(&self, target: &Target) -> bool {
        if !self.ports.is_empty() && !self.ports.contains(&target.port) {
            return false;
        }
        if let Some(pattern) = &self.host {
            if host_matches(pattern, &target.host) {
                return true;
            }
        }
        if let Some(cidr) = &self.cidr {
            if let Some(ip) = target.ip {
                if cidr_contains(cidr, ip) {
                    return true;
                }
            }
        }
        false
    }
}

/// 一次请求的目标。`ip` 可能为 None（CONNECT 时只有域名，没解析）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub ip: Option<IpAddr>,
}

/// 判定结果，同时是审计事件里的 `rule` 字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// 命中用户白名单或自动放行项。
    Allow(String),
    /// 默认拒绝。
    DenyDefault,
}

impl Decision {
    pub fn rule(&self) -> String {
        match self {
            Decision::Allow(reason) => format!("allow:{reason}"),
            Decision::DenyDefault => "deny:default".to_owned(),
        }
    }
    pub fn allowed(&self) -> bool {
        matches!(self, Decision::Allow(_))
    }
}

/// 代理运行期的只读策略。
#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub allow: Vec<EgressAllow>,
    /// 自动放行项（朴捷后端 / 模型 provider / 搜索后端 / Reader / loopback）。
    pub auto_hosts: HashSet<String>,
}

impl Policy {
    /// 从配置构造：用户白名单 + 自动放行项（docs/07 §5.1）。
    pub fn from_config(cfg: &crate::config::Config) -> Self {
        let mut auto_hosts = HashSet::new();
        let mut add_url = |raw: Option<&str>| {
            if let Some(u) = raw.and_then(|s| crate::config::host_of(s)) {
                auto_hosts.insert(u.to_ascii_lowercase());
            }
        };
        add_url(Some(&cfg.api_url));
        add_url(cfg.web_url.as_deref());
        for c in &cfg.connection {
            add_url(c.api_url.as_deref());
        }
        for (_, pk) in &cfg.assistant.keys {
            add_url(pk.host.as_deref());
        }
        if let Some(search) = &cfg.assistant.web.search {
            add_url(search.base_url.as_deref());
        }
        add_url(cfg.assistant.web.fetch.reader_url.as_deref());
        let allow = cfg
            .egress
            .allow
            .iter()
            .map(|a| EgressAllow {
                host: a.host.clone(),
                cidr: a.cidr.clone(),
                ports: a.ports.clone(),
            })
            .collect();
        Self { allow, auto_hosts }
    }

    pub fn decide(&self, target: &Target) -> Decision {
        // loopback 默认放行（docs/07 §5.3），带审计。
        if is_loopback(&target.host) || target.ip.is_some_and(|ip| ip.is_loopback()) {
            return Decision::Allow("auto:loopback".to_owned());
        }
        if self.auto_hosts.contains(&target.host.to_ascii_lowercase()) {
            return Decision::Allow("auto:service".to_owned());
        }
        // 默认端口：给了 ports 就按给的判断；没给就只认 80 / 443。
        if target.port != 80 && target.port != 443 {
            let port_ok = self
                .allow
                .iter()
                .any(|a| a.ports.contains(&target.port) && a.allows(target));
            if !port_ok {
                return Decision::DenyDefault;
            }
        }
        for rule in &self.allow {
            if rule.allows(target) {
                return Decision::Allow("whitelist".to_owned());
            }
        }
        Decision::DenyDefault
    }
}

/// 域名匹配：精确或 `*.suffix`。大小写不敏感。
pub fn host_matches(pattern: &str, host: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if let Some(suffix) = p.strip_prefix("*.") {
        h.ends_with(&format!(".{suffix}")) || h == suffix
    } else {
        p == h
    }
}

/// 极简 CIDR 判定（`a.b.c.d/prefix`），不引新 crate。
/// IPv6 只认精确地址（`/128`）；其余形式保守拒绝，交白名单 host 兜。
pub fn cidr_contains(cidr: &str, ip: IpAddr) -> bool {
    let (base, prefix) = match cidr.split_once('/') {
        Some(v) => v,
        None => return base_ip(cidr) == Some(ip),
    };
    let prefix: u32 = match prefix.parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    match (base_ip(base), ip) {
        (Some(IpAddr::V4(base)), IpAddr::V4(ip)) if prefix <= 32 => {
            let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
            u32::from(base) & mask == u32::from(ip) & mask
        }
        (Some(IpAddr::V6(base)), IpAddr::V6(ip)) if prefix == 128 => base == ip,
        _ => false,
    }
}

fn base_ip(s: &str) -> Option<IpAddr> {
    s.trim().parse().ok()
}

fn is_loopback(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "localhost" || h == "::1" || h.starts_with("127.") || h.ends_with(".localhost")
}

/// 从 `http://host:port/...` 或裸 `host:port` 解析目标。
pub fn parse_authority(raw: &str, default_port: u16) -> Option<Target> {
    let s = raw.trim();
    let authority = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("https://"))
        .unwrap_or(s);
    let authority = authority.split('/').next().unwrap_or(authority);
    if authority.is_empty() {
        return None;
    }
    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
        if p.chars().all(|c| c.is_ascii_digit()) {
            (h.to_owned(), p.parse::<u16>().ok()?)
        } else {
            (authority.to_owned(), default_port)
        }
    } else {
        (authority.to_owned(), default_port)
    };
    let ip = base_ip(&host);
    Some(Target { host, port, ip })
}

/// 代理句柄。drop 时 abort 任务。
pub struct ProxyHandle {
    pub addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ProxyHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// 启动本地代理。成功会把 URL 写进 `PROXY_URL`，供 `spawn` 注入 env。
///
/// 端口由内核分配（`127.0.0.1:0`），避免与用户本机服务冲突。
pub async fn start(policy: Policy) -> anyhow::Result<ProxyHandle> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let url = format!("http://{addr}");
    // 进程内只会 start 一次；重复 start 时保留第一个（单实例已保证）。
    let _ = PROXY_URL.set(url.clone());

    // 写 egress-proxy.json（port + 启动时刻），与 agentd-ingest.json 同目录同风格。
    let info = serde_json::json!({
        "port": addr.port(),
        "url": url,
        "started_at": chrono::Local::now().to_rfc3339(),
    });
    let path = egress_proxy_json_path();
    if let Some(parent) = path.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    tokio::fs::write(&path, serde_json::to_string_pretty(&info)?)
        .await
        .map_err(|e| anyhow::anyhow!("写 egress-proxy.json 失败：{e}"))?;

    let policy = Arc::new(RwLock::new(policy));
    let _ = LIVE_POLICY.set(policy.clone());
    let task = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((socket, _)) => {
                    let policy = policy.clone();
                    tokio::spawn(async move {
                        // 每笔连接读一份快照：读锁不跨 await，配置重载写锁不会被长期占用。
                        let snapshot = policy.read().map(|g| g.clone())
                            .unwrap_or_else(|e| e.into_inner().clone());
                        let _ = handle_conn(socket, snapshot).await;
                    });
                }
                Err(e) => {
                    tracing::warn!(error = %e, "egress 代理 accept 失败");
                    break;
                }
            }
        }
    });

    tracing::info!(%addr, "egress 代理已启动（default-deny）");
    Ok(ProxyHandle { addr, task })
}

fn egress_proxy_json_path() -> PathBuf {
    projecty_dir().join("egress-proxy.json")
}

/// 当前代理 URL。`spawn` 注入 env 用；未启动（如 `--check`）返回 None。
pub fn proxy_url() -> Option<&'static str> {
    PROXY_URL.get().map(|s| s.as_str())
}

/// 读请求首行 + 头，直到 `\r\n\r\n`。够判定目标了。
async fn read_head(stream: &mut TcpStream) -> anyhow::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 1024];
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 64 * 1024 {
            anyhow::bail!("请求头过大");
        }
    }
    Ok(buf)
}

fn head_line(head: &[u8]) -> Option<(String, Vec<String>)> {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let first = lines.next()?.to_owned();
    Some((first, lines.map(str::to_owned).collect()))
}

async fn handle_conn(mut client: TcpStream, policy: Policy) -> anyhow::Result<()> {
    let head = read_head(&mut client).await?;
    let (first, _headers) = head_line(&head).ok_or_else(|| anyhow::anyhow!("无请求首行"))?;
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let raw_target = parts.next().unwrap_or("");

    let (target, is_connect) = if method == "CONNECT" {
        (parse_authority(raw_target, 443), true)
    } else {
        (parse_authority(raw_target, 80), false)
    };
    let target = target.ok_or_else(|| anyhow::anyhow!("无法解析目标：{raw_target}"))?;

    let decision = policy.decide(&target);
    let allowed = decision.allowed();
    let rule = decision.rule();
    egress_audit::record(
        &target,
        &method,
        allowed,
        &rule,
        if is_connect { "connect" } else { "http" },
    );

    // default-deny 只断这一笔 + 落 warn 审计事件（上面 record 已记），**不停整轮**（docs/07 修正）。
    // 理由：查资料时试几个白名单外域名是常态，自动停轮是高误报的强制动作，
    // 会逼用户加宽白名单甚至关掉防火墙，反而更不安全。
    // 真要停轮只有一种情况：命中敏感指纹（工具层 inspect 或 web_fetch URL）。
    if !allowed {
        // 断连接；不回状态码（客户端收到 EOF，报 connection closed）。
        return Ok(());
    }

    let mut upstream = TcpStream::connect((target.host.as_str(), target.port)).await?;
    if is_connect {
        // CONNECT：回 200 后双向透传，不碰 TLS 内容。
        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
    } else {
        // HTTP 绝对 URL：把首行改写成 origin-form 再转发。
        let path = raw_target
            .strip_prefix("http://")
            .or_else(|| raw_target.strip_prefix("https://"))
            .and_then(|s| s.find('/').map(|i| &s[i..]))
            .unwrap_or("/");
        // 重写首行为 origin-form；其余头部（含结尾的 \r\n\r\n）原样带过去。
        // 只换首行这一处，别再补一次空行 —— 那会发出损坏的请求。
        let mut out = format!("{} {} HTTP/1.1\r\n", method, path).into_bytes();
        if let Some(pos) = head.windows(2).position(|w| w == b"\r\n") {
            out.extend_from_slice(&head[pos + 2..]);
        } else {
            out.extend_from_slice(b"\r\n");
        }
        upstream.write_all(&out).await?;
    }

    let (mut cr, mut cw) = tokio::io::split(client);
    let (mut ur, mut uw) = tokio::io::split(upstream);
    let c2u = tokio::io::copy(&mut cr, &mut uw);
    let u2c = tokio::io::copy(&mut ur, &mut cw);
    let _ = tokio::join!(c2u, u2c);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_matches_exact_and_wildcard() {
        assert!(host_matches("github.com", "GitHub.com"));
        assert!(host_matches("*.github.com", "api.github.com"));
        assert!(host_matches("*.github.com", "github.com")); // 裸域也算命中
        assert!(!host_matches("*.github.com", "evil.com"));
    }

    #[test]
    fn cidr_v4() {
        assert!(cidr_contains("10.0.0.0/8", "10.1.2.3".parse().unwrap()));
        assert!(!cidr_contains("10.0.0.0/8", "11.1.2.3".parse().unwrap()));
        assert!(cidr_contains("192.168.1.1", "192.168.1.1".parse().unwrap()));
        assert!(!cidr_contains("garbage", "10.0.0.1".parse().unwrap()));
    }

    #[test]
    fn parse_authority_forms() {
        let t = parse_authority("api.github.com:443", 80).unwrap();
        assert_eq!((t.host.as_str(), t.port), ("api.github.com", 443));
        let t = parse_authority("https://example.com/path", 443).unwrap();
        assert_eq!((t.host.as_str(), t.port), ("example.com", 443));
        let t = parse_authority("127.0.0.1:7861", 80).unwrap();
        assert!(t.ip.is_some());
    }

    #[test]
    fn reload_policy_replaces_the_live_snapshot() {
        // 热更新：界面改白名单保存后，reload_policy 必须让「当前生效策略」按新规则判定。
        // 直接测替换逻辑（不依赖 LIVE_POLICY 是否已由 start 安装）。
        let live = Arc::new(RwLock::new(Policy::default()));
        let target = Target { host: "chatgpt.com".into(), port: 443, ip: None };
        assert!(!live.read().unwrap().decide(&target).allowed());

        let cfg = crate::config::Config {
            egress: crate::config::EgressSettings {
                allow: vec![crate::config::EgressAllowConfig {
                    host: Some("chatgpt.com".into()), cidr: None, ports: vec![443],
                }],
                ..Default::default()
            },
            ..crate::config::Config::empty()
        };
        *live.write().unwrap() = Policy::from_config(&cfg);
        assert!(live.read().unwrap().decide(&target).allowed(), "热更新后应放行");
    }

    #[test]
    fn default_deny_with_auto_loopback() {
        let p = Policy::default();
        assert!(p.decide(&Target { host: "evil.com".into(), port: 443, ip: None }).allowed() == false);
        assert!(p.decide(&Target { host: "localhost".into(), port: 3000, ip: None }).allowed());
    }

    #[test]
    fn user_whitelist_allows() {
        let p = Policy {
            allow: vec![EgressAllow {
                host: Some("*.github.com".into()),
                cidr: None,
                ports: vec![443],
            }],
            auto_hosts: HashSet::new(),
        };
        assert!(p.decide(&Target { host: "api.github.com".into(), port: 443, ip: None }).allowed());
        assert!(!p.decide(&Target { host: "api.github.com".into(), port: 80, ip: None }).allowed());
    }

    /// 真起一个本地上游，验证：白名单外域名被断连（拿不到上游的响应），
    /// 白名单内域名能拿到响应。不依赖外网。
    #[tokio::test]
    async fn proxy_forwards_allowed_and_drops_denied() {
        // 本地上游服务：回一个固定标记。
        let upstream = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                if let Ok((mut s, _)) = upstream.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = s.read(&mut buf).await;
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
                    });
                }
            }
        });

        let policy = Policy {
            allow: vec![EgressAllow {
                host: Some("allowed.test".into()),
                cidr: None,
                ports: vec![upstream_port],
            }],
            auto_hosts: HashSet::new(),
        };
        // 用内部 helper 直接起 listener（不写盘、不占 PROXY_URL），避免与其他测试抢全局。
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let arc = std::sync::Arc::new(policy);
        tokio::spawn(async move {
            loop {
                if let Ok((s, _)) = listener.accept().await {
                    let p = arc.clone();
                    // 测试里把目标重写到上游端口：用 auto_hosts 不行，这里靠 allowed.test 的端口规则。
                    tokio::spawn(async move { let _ = handle_conn_local(s, p, upstream_port).await; });
                }
            }
        });

        // 白名单内：allowed.test:<upstream_port>
        let mut ok = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        ok.write_all(format!("GET http://allowed.test:{upstream_port}/ HTTP/1.1\r\nHost: allowed.test\r\n\r\n").as_bytes()).await.unwrap();
        let mut resp = [0u8; 64];
        let n = tokio::time::timeout(std::time::Duration::from_secs(2), ok.read(&mut resp)).await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&resp[..n]).contains("200 OK"), "白名单内应放行");

        // 白名单外：evil.test → 连接被断（read 返回 0）
        let mut bad = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        bad.write_all(b"GET http://evil.test/ HTTP/1.1\r\nHost: evil.test\r\n\r\n").await.unwrap();
        let mut resp = [0u8; 64];
        let n = tokio::time::timeout(std::time::Duration::from_secs(2), bad.read(&mut resp)).await.unwrap().unwrap();
        assert_eq!(n, 0, "白名单外应断连");
    }

    /// 测试专用：把放行的目标连到给定的本地上游端口（绕过 DNS）。
    #[cfg(test)]
    async fn handle_conn_local(mut client: TcpStream, policy: std::sync::Arc<Policy>, upstream_port: u16) -> anyhow::Result<()> {
        let head = read_head(&mut client).await?;
        let (first, _) = head_line(&head).ok_or_else(|| anyhow::anyhow!("无首行"))?;
        let mut parts = first.split_whitespace();
        let method = parts.next().unwrap_or("").to_ascii_uppercase();
        let raw = parts.next().unwrap_or("");
        let target = parse_authority(raw, 80).ok_or_else(|| anyhow::anyhow!("无法解析"))?;
        let decision = policy.decide(&target);
        if !decision.allowed() {
            return Ok(()); // 断连
        }
        let mut upstream = TcpStream::connect(("127.0.0.1", upstream_port)).await?;
        let path = raw.find('/').map(|i| &raw[i..]).unwrap_or("/");
        let req = format!("{} {} HTTP/1.1\r\n\r\n", method, path);
        upstream.write_all(req.as_bytes()).await?;
        let (mut cr, mut cw) = tokio::io::split(client);
        let (mut ur, mut uw) = tokio::io::split(upstream);
        let _ = tokio::join!(tokio::io::copy(&mut cr, &mut uw), tokio::io::copy(&mut ur, &mut cw));
        Ok(())
    }
}
