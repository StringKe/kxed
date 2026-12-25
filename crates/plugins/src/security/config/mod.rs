mod cors;
mod headers;
mod rate;
mod trusted_proxy;

pub use cors::CorsConfig;
pub use headers::{CspPreset, SecurityHeadersConfig};
pub(crate) use rate::emission;
pub use rate::{
    RateLimitBackendKind, RateLimitConfig, RateLimitFailurePolicy, RouteRateLimitConfig,
};
pub use trusted_proxy::{TrustedProxyConfig, TrustedProxyPolicy};

use kxed_core::http::HeaderValue;
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{Value, json};

const MAX_HEADER_BYTES: usize = 8_192;
const MAX_TRUSTED_HOSTS: usize = 64;

/// `security` 配置段，控制请求体上限、限流、CORS、无状态 CSRF、安全响应头、可信代理、Host 白名单与 HTTPS 重定向。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct SecurityConfig {
    /// 单次 HTTP 请求体的最大读取字节数（`1..=1073741824`，默认 2 MiB）。
    pub max_body_bytes: usize,
    /// 全局限流、路径前缀分档限流与计数后端配置。
    pub rate_limit: RateLimitConfig,
    /// 跨源资源共享（CORS）与 WebSocket 握手 `Origin` 校验配置。
    pub cors: CorsConfig,
    /// 基于 `Sec-Fetch-Site` 与 `Origin` 的无状态跨站写请求防护配置。
    pub csrf: CsrfConfig,
    /// 默认注入的安全响应头配置。
    pub headers: SecurityHeadersConfig,
    /// 反向代理转发头采信策略与可信代理网段配置。
    pub trusted_proxy: TrustedProxyConfig,
    /// 允许访问业务端口的主机名白名单（精确域名、IP 字面量或 `*.后缀`，最多 64 项；为空时不限制）。
    pub trusted_hosts: Vec<String>,
    /// 明文 HTTP 请求重定向或拒绝策略配置。
    pub https_redirect: HttpsRedirectConfig,
}

/// `security.https_redirect` 配置：开启后明文 `GET`/`HEAD` 返回 308 跳转至 `https://`，其余明文方法返回 400 `http_https_required`。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct HttpsRedirectConfig {
    /// 是否启用强制 HTTPS 跳转与明文写请求拦截（默认 `false`）。
    pub enabled: bool,
}

/// `security.csrf` 配置：对非安全 HTTP 方法校验 `Sec-Fetch-Site` 与 `Origin`，缺失来源头时拦截携带 `Cookie` 的请求。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct CsrfConfig {
    /// 是否启用无状态跨站写请求拦截（默认 `true`）。
    pub enabled: bool,
}

kxed_core::config_section!(
    SecurityConfig,
    owners = [crate::security::SecurityPlugin],
    cluster_consistent = [
        "rate_limit.backend",
        "rate_limit.requests_per_second",
        "rate_limit.burst",
        "rate_limit.routes"
    ],
    secret_keys = [
        "trusted_proxy.origin_secret",
        "trusted_proxy.origin_secrets"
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
                "backend_timeout": "100ms",
                "on_backend_failure": "local"
            },
            "cors": {
                "allow_origins": [],
                "allow_credentials": false,
                "enforce_websocket_origin": true,
                "websocket_origin_exempt_paths": [],
                "exempt_path_prefixes": [],
                "exempt_paths": [],
                "allow_headers": ["accept", "authorization", "content-type", "x-csrf-token"]
            },
            "csrf": {
                "enabled": true
            },
            "headers": {
                "hsts": "max-age=31536000; includeSubDomains",
                "hsts_on_http": false,
                "csp_preset": null,
                "content_security_policy": null,
                "x_content_type_options": "nosniff",
                "referrer_policy": "same-origin"
            },
            "trusted_proxy": {
                "policy": "unset",
                "rate_key_buckets": 4096,
                "cidrs": [],
                "client_ip_header": null,
                "trust_forwarded_host": false,
                "origin_secret_header": null,
                "origin_secret": null,
                "origin_secrets": []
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
        validate_trusted_hosts(&self.trusted_hosts)?;
        if self.https_redirect.enabled && self.trusted_hosts.is_empty() {
            return Err(section_error(
                "https_redirect.enabled requires non-empty trusted_hosts to prevent open redirect via Host header injection",
            ));
        }
        Ok(())
    }
}

fn validate_trusted_hosts(entries: &[String]) -> Result<(), ConfigError> {
    if entries.len() > MAX_TRUSTED_HOSTS {
        return Err(section_error(format!(
            "trusted_hosts accepts at most {MAX_TRUSTED_HOSTS} entries"
        )));
    }
    match entries
        .iter()
        .position(|entry| crate::security::guards::host::pattern(entry).is_none())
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
