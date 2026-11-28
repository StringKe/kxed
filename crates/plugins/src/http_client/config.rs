//! `http_client.*`：出站请求的缺省期限、User-Agent、在途上限与目标地址过滤。单次调用用 `.timeout(..)` 改期限，请求带调用方期限时再取两者中较短的一个。

use kxed_core::{ConfigError, ConfigSection};
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct HttpClientConfig {
    /// 一次尝试从建连到读完回包的上限。
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
    /// 建连（含 DNS 与 TLS 握手）的上限，不超过 `timeout`。
    #[serde(with = "kxed_duration")]
    pub connect_timeout: Duration,
    pub user_agent: String,
    /// 本进程同时在途的出站请求上限。
    pub max_in_flight: usize,
    /// 本进程正在读入的回包字节合计上限；回包整读进内存，单个回包另受 `MAX_RESPONSE_BYTES` 约束。
    pub max_in_flight_response_bytes: usize,
    /// 全部请求都只发往公网地址，被拒时是 500 `http_client_private_upstream_denied`；缺省关闭，本地开发与内网服务调用常连回环和私网地址。
    pub only_public_targets: bool,
}

const DEFAULT_MAX_IN_FLIGHT: usize = 128;
const MAX_IN_FLIGHT_LIMIT: u64 = 65_536;
/// 16 个最大回包，几百个普通 JSON 回包并发读取时不受它限制。
const DEFAULT_MAX_IN_FLIGHT_RESPONSE_BYTES: usize = 256 * 1024 * 1024;
const MAX_IN_FLIGHT_RESPONSE_BYTES_LIMIT: u64 = 64 * 1024 * 1024 * 1024;

kxed_core::config_section!(
    HttpClientConfig,
    owners = [crate::http_client::HttpClientPlugin]
);

impl ConfigSection for HttpClientConfig {
    const NAMESPACE: &'static str = "http_client";

    fn defaults() -> Value {
        json!({
            "timeout": "10s",
            "connect_timeout": "3s",
            "user_agent": concat!("kxed/", env!("CARGO_PKG_VERSION")),
            "max_in_flight": DEFAULT_MAX_IN_FLIGHT,
            "max_in_flight_response_bytes": DEFAULT_MAX_IN_FLIGHT_RESPONSE_BYTES,
            "only_public_targets": false,
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "timeout",
            self.timeout,
            Duration::from_millis(10),
            Duration::from_secs(300),
        )?;
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "connect_timeout",
            self.connect_timeout,
            Duration::from_millis(10),
            self.timeout,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_in_flight",
            self.max_in_flight as u64,
            1,
            MAX_IN_FLIGHT_LIMIT,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_in_flight_response_bytes",
            self.max_in_flight_response_bytes as u64,
            crate::http_client::MAX_RESPONSE_BYTES as u64,
            MAX_IN_FLIGHT_RESPONSE_BYTES_LIMIT,
        )?;
        if self.user_agent.trim().is_empty() || HeaderValue::from_str(&self.user_agent).is_err() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "user_agent must be non-empty visible ASCII header text".to_string(),
            });
        }
        Ok(())
    }
}

/// 与 `ConfigSection::defaults` 同一组取值，供不读配置直接构造 [`HttpClient`](crate::http_client::HttpClient) 的地方使用。
impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(3),
            user_agent: concat!("kxed/", env!("CARGO_PKG_VERSION")).to_string(),
            max_in_flight: DEFAULT_MAX_IN_FLIGHT,
            max_in_flight_response_bytes: DEFAULT_MAX_IN_FLIGHT_RESPONSE_BYTES,
            only_public_targets: false,
        }
    }
}

impl HttpClientConfig {
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_connect_timeout(mut self, connect_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self
    }

    pub fn with_user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = user_agent.into();
        self
    }

    pub fn with_max_in_flight(mut self, max_in_flight: usize) -> Self {
        self.max_in_flight = max_in_flight;
        self
    }

    pub fn with_max_in_flight_response_bytes(
        mut self,
        max_in_flight_response_bytes: usize,
    ) -> Self {
        self.max_in_flight_response_bytes = max_in_flight_response_bytes;
        self
    }

    pub fn with_only_public_targets(mut self, only_public_targets: bool) -> Self {
        self.only_public_targets = only_public_targets;
        self
    }
}
