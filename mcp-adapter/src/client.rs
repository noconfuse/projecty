//! Open API HTTP 客户端。所有请求携带 X-API-Key 头, 后端 CurrentUser 提取器自动识别身份。
//!
//! 额外携带:
//!   - X-Request-Source: mcp          ← 让后端 middleware 知道"这是 MCP 请求"
//!   - X-MCP-Agent-Info: { name, version, model }  ← 让后端审计知道"这是哪个 Agent 发的"

use anyhow::{Context, Result};
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Client, Method, RequestBuilder, Response};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::Mutex;

/// 「连不上后端」这句话唯一的写法 —— 四个请求出口共用。
///
/// ⚠️ 为什么不能只把 reqwest 那句甩出去：它原话是 `HTTP send: <url>` /
///    `error sending request for url (…)`，只说「没成功」，不说该动哪里。
///    2026-11-07 Windows 实测：所有朴捷工具都只回 `HTTP send: http://192.168.1.13:8080/…`，
///    用户只能猜（猜的是「vite 是不是只转发 localhost」，实际是后端 `PROJECTY_BIND_HOST`
///    默认绑了 `127.0.0.1`，局域网里另一台机器根本打不进来）。
///    一个动作：**核对这个地址**。
fn net_err(what: &str, url: &str) -> String {
    format!(
        "{what}：连不上朴捷后端 {url} —— 到 设置 → 服务器 核对这个地址\
         （后端只听 127.0.0.1 时，局域网里别的机器打不进来）"
    )
}

/// Agent 身份元数据: 从 MCP initialize 的 clientInfo 拿到,
/// 同时可通过环境变量覆盖/补充 (某些 Agent 不发 clientInfo)。
#[derive(Clone, Debug, Default)]
pub struct AgentInfo {
    pub name: Option<String>,
    pub version: Option<String>,
    pub model: Option<String>,
}

impl AgentInfo {
    pub fn to_json(&self) -> Option<Value> {
        let mut map = serde_json::Map::new();
        if let Some(n) = &self.name {
            map.insert("name".into(), Value::String(n.clone()));
        }
        if let Some(v) = &self.version {
            map.insert("version".into(), Value::String(v.clone()));
        }
        if let Some(m) = &self.model {
            map.insert("model".into(), Value::String(m.clone()));
        }
        if map.is_empty() {
            None
        } else {
            Some(Value::Object(map))
        }
    }

    /// 合并 MCP initialize 拿到的 clientInfo + 启动时的环境变量快照。
    pub fn merge(&mut self, client_info: Option<&Value>, overrides: &CliOverrides) {
        // 先从 clientInfo 取
        if let Some(info) = client_info.and_then(|v| v.as_object()) {
            if let Some(n) = info.get("name").and_then(|v| v.as_str()) {
                self.name.get_or_insert_with(|| n.to_owned());
            }
            if let Some(v) = info.get("version").and_then(|v| v.as_str()) {
                self.version.get_or_insert_with(|| v.to_owned());
            }
        }
        // 环境变量覆盖 (显式指定比 Agent 自报更可信)
        if let Some(n) = &overrides.agent_name {
            self.name = Some(n.clone());
        }
        if let Some(v) = &overrides.agent_version {
            self.version = Some(v.clone());
        }
        if let Some(m) = &overrides.agent_model {
            self.model = Some(m.clone());
        }
    }
}

/// 启动时 CLI 配置快照 (用于 AgentInfo merge)
#[derive(Clone, Debug, Default)]
pub struct CliOverrides {
    pub agent_name: Option<String>,
    pub agent_version: Option<String>,
    pub agent_model: Option<String>,
}

#[derive(Clone)]
pub struct ApiClient {
    http: Client,
    base_url: String,
    /// API Key 明文 (wiki_edit_content 走 collab WebSocket 时用于 auth 帧认证)。
    api_key: String,
    /// Agent 身份元数据 (动态: initialize 后可能更新)
    agent_info: Arc<Mutex<AgentInfo>>,
}

/// 构造带认证默认头的 reqwest Client。
/// stdio 模式每进程一个; Streamable HTTP 模式全 server 共享一个 (连接池复用)。
pub fn build_http_client(api_key: &str) -> Result<Client> {
    let mut headers = HeaderMap::new();
    let val = HeaderValue::from_str(api_key).context("invalid API key value for header")?;
    headers.insert("X-API-Key", val);
    headers.insert("X-Request-Source", HeaderValue::from_static("mcp"));

    Client::builder()
        .default_headers(headers)
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .context("create reqwest client")
}

impl ApiClient {
    pub fn new(base_url: &str, api_key: &str, agent_info: Arc<Mutex<AgentInfo>>) -> Result<Self> {
        let http = build_http_client(api_key)?;
        Ok(Self::with_shared(http, base_url, api_key, agent_info))
    }

    /// 用已构造好的 reqwest Client 创建 ApiClient (共享底层连接池)。
    /// Streamable HTTP 模式下每个 session 一份 ApiClient (独立 AgentInfo, 多 Agent 不互相覆盖审计身份),
    /// 但共享同一个 Client 的连接池。
    pub fn with_shared(
        http: Client,
        base_url: &str,
        api_key: &str,
        agent_info: Arc<Mutex<AgentInfo>>,
    ) -> Self {
        Self {
            http,
            base_url: base_url.to_owned(),
            api_key: api_key.to_owned(),
            agent_info,
        }
    }

    /// Open API 根 (`http://host:8080`, 不含 /api/v1 —— 请求路径在 request() 里拼)。
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// API Key 明文 (collab WebSocket auth 帧用)。
    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    /// 前端 UI 的访问根 (去掉 /api/v1 前缀)。
    /// 用于把资源 id/key 拼成可点击的前端 URL。
    pub fn web_base(&self) -> &str {
        let s = self.base_url.as_str();
        s.strip_suffix("/api/v1").unwrap_or(s.trim_end_matches('/'))
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request(Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::POST, path, Some(body)).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::PATCH, path, Some(body)).await
    }

    pub async fn put(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::PUT, path, Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.request(Method::DELETE, path, None).await
    }

    /// 拿原始文本响应 (export_tasks 下载 CSV 用)。⚠️ 必须走 `with_agent_info`, 否则
    /// 这次调用在审计里没有 Agent 身份 (历史教训: 早期版本绕过它, 导出日志 Agent 恒为空)。
    pub async fn get_text(&self, path: &str) -> Result<String> {
        let url = format!("{}/api/v1{}", self.base_url, path);
        let req = self.with_agent_info(self.http.get(&url)).await;
        let resp = req
            .send()
            .await
            .with_context(|| net_err("请求没发出去", &url))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .with_context(|| net_err("响应没读完整", &url))?;
        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "{} {} → {}: {}",
                status.as_str(),
                url,
                status,
                text
            ));
        }
        Ok(text)
    }

    /// 拿原始字节响应 (download_task_attachment 附件落盘用)。⚠️ 同 get_text:
    /// 必须走 `with_agent_info`, 否则审计里 Agent 身份为空。
    pub async fn get_bytes(&self, path: &str) -> Result<Vec<u8>> {
        let url = format!("{}/api/v1{}", self.base_url, path);
        let req = self.with_agent_info(self.http.get(&url)).await;
        let resp = req
            .send()
            .await
            .with_context(|| net_err("请求没发出去", &url))?;
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .with_context(|| net_err("响应没读完整", &url))?;
        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "{} {} → {}: {}",
                status.as_str(),
                url,
                status,
                String::from_utf8_lossy(&bytes)
            ));
        }
        Ok(bytes.to_vec())
    }

    /// PUT 原始字节 body (附件分片上传), 带 X-Checksum-Sha256 头; 响应按 envelope JSON 解包。
    /// 错误消息以状态码开头 (如 "404 ..."), tools 层据此判断「会话被清理需重建」。
    pub async fn put_bytes(
        &self,
        path: &str,
        body: Vec<u8>,
        checksum_sha256: &str,
    ) -> Result<Value> {
        let url = format!("{}/api/v1{}", self.base_url, path);
        let req = self
            .http
            .put(&url)
            .header("X-Checksum-Sha256", checksum_sha256)
            .header("Content-Type", "application/octet-stream")
            .body(body);
        let req = self.with_agent_info(req).await;
        let resp = req
            .send()
            .await
            .with_context(|| net_err("请求没发出去", &url))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .with_context(|| net_err("响应没读完整", &url))?;
        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "{} {} → {}: {}",
                status.as_str(),
                url,
                status,
                text
            ));
        }
        let value: Value =
            serde_json::from_str(&text).with_context(|| format!("parse JSON: {url}"))?;
        Ok(value.get("data").cloned().unwrap_or(value))
    }

    /// 给请求补上 `X-MCP-Agent-Info`(让后端审计知道这次调用是哪个 Agent 发的)。
    ///
    /// ⚠️ 用 `lock().await` 而不是 `try_lock()`:`try_lock` 在锁被占时**静默跳过**,
    /// 而「这次调用没带上 Agent 身份」在审计上是不可逆的信息丢失。
    ///
    /// ⚠️ **每个真正发请求的方法都必须经过这里。**
    async fn with_agent_info(&self, mut req: RequestBuilder) -> RequestBuilder {
        let guard = self.agent_info.lock().await;
        if let Some(json) = guard.to_json()
            && let Ok(val) = HeaderValue::from_str(&json.to_string())
        {
            req = req.header("X-MCP-Agent-Info", val);
        }
        req
    }

    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let url = format!("{}/api/v1{}", self.base_url, path);
        let mut req = self.http.request(method, &url);
        if let Some(b) = body {
            req = req.json(&b);
        }
        // 动态注入 Agent 身份 header (每次请求都读最新的 agent_info,
        // initialize 后才会完整, 但 header 是 req 默认之外临时加的)
        let req = self.with_agent_info(req).await;
        let resp: Response = req
            .send()
            .await
            .with_context(|| net_err("请求没发出去", &url))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .with_context(|| net_err("响应没读完整", &url))?;

        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "{} {} → {}: {}",
                status.as_str(),
                url,
                status,
                text
            ));
        }

        let value: Value =
            serde_json::from_str(&text).with_context(|| format!("parse JSON: {url}"))?;
        // envelope 解包: { data: ..., meta: ... } → data
        Ok(value.get("data").cloned().unwrap_or(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 「连不上后端」的说法**只有一个家**：每个发请求 / 读响应的出口都走 `net_err`。
    ///
    /// ⚠️ 为什么钉源码而不只是测函数：坏味道是「各处各写一句、每句都不给出路」——
    ///    函数留着、某处又退回裸的 reqwest 那句，测试照样过，用户那边又瞎一次
    ///    （2026-11-07 Windows 实测就是这四处）。
    /// ⚠️ 数的是**结构**（几个出口 = 几次 net_err），不是「文件里不许出现某几个字」：
    ///    上面那段文档必须引用 reqwest 原话才算说清了为什么。
    #[test]
    fn network_failures_have_one_wording() {
        let src = include_str!("client.rs");
        // 拼出来而不是写死：写死的话这条测试自己就含这个串，永远数不准。
        let call = format!(".with_context(|| {}(", "net_err");
        // 只数 `#[cfg(test)]` 以上的**真实出口**：下面这几行自己就写着 `.send()`、`.text()`，
        // 一起算的话每个出口凭空多一份（2026-11-07 第一版就这么数出 11 : 8）。
        let prod = src
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_default();
        let sends = prod.matches(".send()").count();
        let reads = prod.matches(".text()").count() + prod.matches(".bytes()").count();
        assert!(sends >= 4, "出口数量对不上（{sends}）—— 测试的口径过期了");
        assert_eq!(
            prod.matches(&call).count(),
            sends + reads,
            "每个出口两处（发出去 / 读回来）都得有一句 net_err"
        );
    }

    /// 报错里得同时有**那个地址**和**该动的地方**，否则等于没修。
    #[test]
    fn net_err_names_the_address_and_one_action() {
        let s = net_err("请求没发出去", "http://192.168.1.13:8080/api/v1/me");
        assert!(s.contains("http://192.168.1.13:8080/api/v1/me"), "{s}");
        assert!(s.contains("设置 → 服务器"), "{s}");
        assert!(s.starts_with("请求没发出去"), "{s}");
    }
}
