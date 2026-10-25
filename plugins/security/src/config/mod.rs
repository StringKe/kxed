mod cors;
mod headers;
mod rate;

pub use cors::CorsConfig;
pub use headers::SecurityHeadersConfig;
pub(crate) use rate::emission;
pub use rate::{
    RateLimitBackendKind, RateLimitConfig, RouteRateLimitConfig, TrustedProxyConfig,
    TrustedProxyPolicy,
};

use axum::http::HeaderValue;
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_HEADER_BYTES: usize = 8_192;
const MAX_TRUSTED_HOSTS: usize = 64;

/// 只经配置加载构造（`ctx.config::<SecurityConfig>()?` 或 `ConfigRepository::config`），新增配置键不破坏读字段的代码。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct SecurityConfig {
    pub max_body_bytes: usize,
    pub rate_limit: RateLimitConfig,
    pub cors: CorsConfig,
    pub csrf: CsrfConfig,
    pub headers: SecurityHeadersConfig,
    pub trusted_proxy: TrustedProxyConfig,
    /// 业务端口接受的主机名：精确主机名、IP 字面量或 `*.后缀`；空表不检查。
    pub trusted_hosts: Vec<String>,
    pub https_redirect: HttpsRedirectConfig,
}

/// 明文请求的 GET 与 HEAD 308 到 `https://` 同路径，其余方法 400；可信代理的 `X-Forwarded-Proto` 决定请求是否已是 HTTPS。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct HttpsRedirectConfig {
    pub enabled: bool,
}

/// 非安全方法的跨站拒绝：先看 `Sec-Fetch-Site`，再看 `Origin` 与 `Host`，两者都缺时只放行不带 `Cookie` 的请求。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct CsrfConfig {
    pub enabled: bool,
}
// Redis 限流的 key 不含发放间隔与 burst，后跳钳位按本进程的 burst 改写共享计数，配置不一致时 burst 大的进程多放行。
kxed_core::config_section!(
    SecurityConfig,
    owners = [crate::SecurityPlugin],
    cluster_consistent = [
        "rate_limit.backend",
        "rate_limit.requests_per_second",
        "rate_limit.burst",
        "rate_limit.routes"
    ]
);

impl ConfigSection for SecurityConfig {
    const NAMESPACE: &'static str = "security";

    fn defaults() -> Value {
        json!({
            "max_body_bytes": 2_097_152,
            "rate_limit": {
                "backend": "memory",
                "requests_per_second": 100,
                "burst": 200,
                "routes": [],
                "backend_timeout": "100ms"
            },
            "cors": {
                "allow_origins": [],
                "allow_credentials": false,
                "enforce_websocket_origin": true,
                // x-csrf-token 是 SessionPlugin 的 CSRF_HEADER；security 不依赖 session，两处字面量要一致。
                "allow_headers": ["accept", "authorization", "content-type", "x-csrf-token"]
            },
            "csrf": {
                "enabled": true
            },
            "headers": {
                "hsts": "max-age=31536000; includeSubDomains",
                "content_security_policy": "default-src 'none'; frame-ancestors 'none'; base-uri 'none'",
                "x_content_type_options": "nosniff",
                "referrer_policy": "no-referrer"
            },
            "trusted_proxy": {
                "policy": "unset",
                "rate_key_buckets": 4096,
                "cidrs": []
            },
            "trusted_hosts": [],
            "https_redirect": {
                "enabled": false
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_body_bytes",
            self.max_body_bytes as u64,
            1,
            1 << 30,
        )?;
        self.rate_limit.validate()?;
        self.trusted_proxy.validate()?;
        self.cors.validate()?;
        self.headers.validate()?;
        validate_trusted_hosts(&self.trusted_hosts)
    }
}

/// 错误只报下标，不回显条目原文。
fn validate_trusted_hosts(entries: &[String]) -> Result<(), ConfigError> {
    if entries.len() > MAX_TRUSTED_HOSTS {
        return Err(section_error(format!(
            "trusted_hosts accepts at most {MAX_TRUSTED_HOSTS} entries"
        )));
    }
    match entries
        .iter()
        .position(|entry| crate::host::pattern(entry).is_none())
    {
        Some(index) => Err(section_error(format!(
            "trusted_hosts[{index}] must be a host name, an IP address or *.suffix, without scheme, port, path or other wildcards"
        ))),
        None => Ok(()),
    }
}

fn validate_header(name: &str, value: &str) -> Result<(), ConfigError> {
    if value.is_empty() || value.len() > MAX_HEADER_BYTES || HeaderValue::from_str(value).is_err() {
        Err(section_error(format!(
            "{name} is not a valid bounded HTTP header value"
        )))
    } else {
        Ok(())
    }
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: SecurityConfig::NAMESPACE,
        message: message.into(),
    }
}
