//! `http_client.*`：出站请求的缺省期限与 User-Agent。单次调用用 `.timeout(..)` 改期限，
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
}

kxed_core::config_section!(HttpClientSettings, plugins = [crate::HttpClientPlugin]);

impl ConfigSection for HttpClientSettings {
    const NAMESPACE: &'static str = "http_client";

    fn defaults() -> Value {
        json!({
            "timeout": "10s",
            "connect_timeout": "3s",
            "user_agent": concat!("kxed/", env!("CARGO_PKG_VERSION")),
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
        }
    }
}
