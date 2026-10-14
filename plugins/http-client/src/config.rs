//! `http_client.*`：出站请求的缺省期限、User-Agent 与在途上限。单次调用用 `.timeout(..)` 改期限，
//! 请求带调用方期限时再取两者中较短的一个。

use kxed_core::{ConfigError, ConfigSection};
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HttpClientSettings {
    /// 一次尝试从建连到读完回包的上限。
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
    /// 建连（含 DNS 与 TLS 握手）的上限，不超过 `timeout`。
    #[serde(with = "humantime_serde")]
    pub connect_timeout: Duration,
    pub user_agent: String,
    /// 本进程同时在途的出站请求上限，回包整读进内存，它乘以 `MAX_RESPONSE_BYTES` 是回包缓冲的总上界。
    pub max_in_flight: usize,
}

/// 128 个在途请求、每个回包至多 16 MiB，回包缓冲不超过 2 GiB。
const DEFAULT_MAX_IN_FLIGHT: usize = 128;
const MAX_IN_FLIGHT_LIMIT: u64 = 65_536;

kxed_core::config_section!(HttpClientSettings, plugins = [crate::HttpClientPlugin]);

impl ConfigSection for HttpClientSettings {
    const NAMESPACE: &'static str = "http_client";

    fn defaults() -> Value {
        json!({
            "timeout": "10s",
            "connect_timeout": "3s",
            "user_agent": concat!("kxed/", env!("CARGO_PKG_VERSION")),
            "max_in_flight": DEFAULT_MAX_IN_FLIGHT,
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
        if self.user_agent.trim().is_empty() || HeaderValue::from_str(&self.user_agent).is_err() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "user_agent must be non-empty visible ASCII header text".to_string(),
            });
        }
        Ok(())
    }
}

/// 与 `ConfigSection::defaults` 同一组取值，供不读配置直接构造 [`HttpClient`](crate::HttpClient) 的地方使用。
impl Default for HttpClientSettings {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(3),
            user_agent: concat!("kxed/", env!("CARGO_PKG_VERSION")).to_string(),
            max_in_flight: DEFAULT_MAX_IN_FLIGHT,
        }
    }
}
