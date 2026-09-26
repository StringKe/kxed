use axum::http::HeaderValue;
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use url::Url;

pub const MAX_CORS_ORIGINS: usize = 128;
pub const MAX_RATE_KEY_BUCKETS: u32 = 65_536;
const MAX_ORIGIN_BYTES: usize = 2_048;
const MAX_HEADER_BYTES: usize = 8_192;

#[derive(Clone, Deserialize)]
pub struct SecurityConfig {
    pub body_limit_bytes: usize,
    pub request_timeout_ms: u64,
    pub rate_limit: RateLimitConfig,
    pub cors: CorsConfig,
    pub headers: SecurityHeadersConfig,
    pub trusted_proxy: TrustedProxyConfig,
}

#[derive(Clone, Deserialize)]
pub struct RateLimitConfig {
    pub requests_per_second: u32,
    pub burst: u32,
}

#[derive(Clone, Deserialize)]
pub struct CorsConfig {
    #[serde(default)]
    pub allow_origins: Vec<String>,
    pub allow_credentials: bool,
    pub enforce_websocket_origin: bool,
}

#[derive(Clone, Deserialize)]
pub struct SecurityHeadersConfig {
    pub hsts: String,
    pub content_security_policy: String,
    pub x_content_type_options: String,
    pub referrer_policy: String,
}

#[derive(Clone, Deserialize)]
pub struct TrustedProxyConfig {
    pub policy: TrustedProxyPolicy,
    pub rate_key_buckets: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrustedProxyPolicy {
    Disabled,
    ForwardedHeaders,
}

impl ConfigSection for SecurityConfig {
    const NAMESPACE: &'static str = "security";

    fn defaults() -> Value {
        json!({
            "body_limit_bytes": 1_048_576,
            "request_timeout_ms": 30_000,
            "rate_limit": {
                "requests_per_second": 100,
                "burst": 200
            },
            "cors": {
                "allow_origins": [],
                "allow_credentials": false,
                "enforce_websocket_origin": false
            },
            "headers": {
                "hsts": "max-age=31536000; includeSubDomains",
                "content_security_policy": "default-src 'none'; frame-ancestors 'none'; base-uri 'none'",
                "x_content_type_options": "nosniff",
                "referrer_policy": "no-referrer"
            },
            "trusted_proxy": {
                "policy": "disabled",
                "rate_key_buckets": 4096
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "body_limit_bytes",
            self.body_limit_bytes as u64,
            1,
            1 << 30,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "request_timeout_ms",
            self.request_timeout_ms,
            1,
            300_000,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "rate_limit.requests_per_second",
            self.rate_limit.requests_per_second as u64,
            1,
            1_000_000,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "rate_limit.burst",
            self.rate_limit.burst as u64,
            1,
            1_000_000,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "trusted_proxy.rate_key_buckets",
            self.trusted_proxy.rate_key_buckets as u64,
            1,
            MAX_RATE_KEY_BUCKETS as u64,
        )?;
        self.cors.validate()?;
        self.headers.validate()
    }
}

impl CorsConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        if self.allow_origins.len() > MAX_CORS_ORIGINS {
            return Err(section_error(format!(
                "cors.allow_origins must contain at most {MAX_CORS_ORIGINS} entries"
            )));
        }
        let wildcard = self.allow_origins.iter().any(|origin| origin == "*");
        if wildcard && self.allow_credentials {
            return Err(section_error(
                "cors wildcard origin cannot be combined with credentials",
            ));
        }
        if wildcard && self.allow_origins.len() != 1 {
            return Err(section_error(
                "cors wildcard origin cannot be combined with explicit origins",
            ));
        }
        if self.enforce_websocket_origin && (wildcard || self.allow_origins.is_empty()) {
            return Err(section_error(
                "cors.enforce_websocket_origin requires a non-wildcard cors.allow_origins list",
            ));
        }
        let mut unique = HashSet::with_capacity(self.allow_origins.len());
        for origin in &self.allow_origins {
            validate_origin(origin)?;
            if !unique.insert(origin) {
                return Err(section_error("cors.allow_origins contains a duplicate"));
            }
        }
        Ok(())
    }
}

impl SecurityHeadersConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        validate_header("headers.hsts", &self.hsts)?;
        validate_hsts(&self.hsts)?;
        validate_header(
            "headers.content_security_policy",
            &self.content_security_policy,
        )?;
        if self.content_security_policy.trim().is_empty() {
            return Err(section_error(
                "headers.content_security_policy must not be empty",
            ));
        }
        if !self.x_content_type_options.eq_ignore_ascii_case("nosniff") {
            return Err(section_error(
                "headers.x_content_type_options must be nosniff",
            ));
        }
        validate_header(
            "headers.x_content_type_options",
            &self.x_content_type_options,
        )?;
        validate_referrer_policy(&self.referrer_policy)
    }
}

fn validate_origin(origin: &str) -> Result<(), ConfigError> {
    if origin == "*" {
        return Ok(());
    }
    if origin.len() > MAX_ORIGIN_BYTES {
        return Err(section_error(
            "cors.allow_origins entries must not exceed 2048 bytes",
        ));
    }
    let url = Url::parse(origin)
        .map_err(|_| section_error("cors.allow_origins contains an invalid origin"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(section_error(
            "cors.allow_origins entries must use the http or https scheme",
        ));
    }
    // 浏览器按 WHATWG URL 序列化 Origin（IPv4 简写展开、IPv6 压缩、IDN 转 punycode、
    // 百分号解码、小写、省略默认端口），allowlist 按字节比较，配置必须已是这个形式。
    let serialized = url.origin().ascii_serialization();
    if serialized != origin {
        return Err(section_error(format!(
            "cors.allow_origins entries must be serialized HTTP origins without path, query, fragment, user info, default port, or uppercase letters; write `{serialized}`"
        )));
    }
    validate_header("cors.allow_origins", origin)
}

fn validate_hsts(value: &str) -> Result<(), ConfigError> {
    let max_age = value.split(';').find_map(|directive| {
        let directive = directive.trim().to_ascii_lowercase();
        directive
            .strip_prefix("max-age=")
            .and_then(|seconds| seconds.parse::<u64>().ok())
    });
    if max_age.is_some_and(|seconds| seconds > 0) {
        Ok(())
    } else {
        Err(section_error(
            "headers.hsts must contain a positive max-age directive",
        ))
    }
}

fn validate_referrer_policy(value: &str) -> Result<(), ConfigError> {
    const ALLOWED: [&str; 8] = [
        "no-referrer",
        "no-referrer-when-downgrade",
        "origin",
        "origin-when-cross-origin",
        "same-origin",
        "strict-origin",
        "strict-origin-when-cross-origin",
        "unsafe-url",
    ];
    if ALLOWED.contains(&value) {
        validate_header("headers.referrer_policy", value)
    } else {
        Err(section_error("headers.referrer_policy is unsupported"))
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
