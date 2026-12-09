//! 统一的出站 HTTP 客户端构造器：收口连接超时、整体超时、User-Agent 与默认禁止重定向策略，
//! 避免各模块散落裸 `reqwest::Client::builder()` 导致安全与超时语义漂移。

use reqwest::redirect::Policy;
use std::time::Duration;

/// 默认连接超时（10 秒）。
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 出站 HTTP 客户端基础选项。
#[derive(Clone, Debug)]
pub struct OutboundHttpOptions {
    /// TCP + TLS 建连超时（默认 10 秒）。
    pub connect_timeout: Duration,
    /// 单次请求总超时（`None` 时由外层取消或单次请求控制）。
    pub timeout: Option<Duration>,
    /// 自定义 `User-Agent`；为 `None` 时不强制覆盖。
    pub user_agent: Option<String>,
    /// 重定向策略；默认禁止重定向（`Policy::none()`）。
    pub allow_redirects: bool,
}

impl Default for OutboundHttpOptions {
    fn default() -> Self {
        Self {
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            timeout: None,
            user_agent: None,
            allow_redirects: false,
        }
    }
}

impl OutboundHttpOptions {
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn with_connect_timeout(mut self, connect_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self
    }

    pub fn with_user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = Some(user_agent.into());
        self
    }
}

/// 按统一基线返回可进一步定制（如 `dns_resolver`、自定义 `redirect`）的 `reqwest::ClientBuilder`。
pub fn client_builder(options: &OutboundHttpOptions) -> reqwest::ClientBuilder {
    let mut builder = reqwest::Client::builder().connect_timeout(options.connect_timeout);
    if let Some(timeout) = options.timeout {
        builder = builder.timeout(timeout);
    }
    if let Some(user_agent) = &options.user_agent {
        builder = builder.user_agent(user_agent.as_str());
    }
    if !options.allow_redirects {
        builder = builder.redirect(Policy::none());
    }
    builder
}

/// 按统一基线直接构造 `reqwest::Client`。
pub fn build_client(options: &OutboundHttpOptions) -> Result<reqwest::Client, reqwest::Error> {
    client_builder(options).build()
}
