use super::{section_error, validate_header};
use kxed_core::ConfigError;
use serde::Deserialize;
use std::collections::HashSet;
use url::Url;

const MAX_CORS_ORIGINS: usize = 128;
const MAX_ORIGIN_BYTES: usize = 2_048;

#[derive(Clone, Deserialize)]
pub struct CorsConfig {
    #[serde(default)]
    pub allow_origins: Vec<String>,
    pub allow_credentials: bool,
    pub enforce_websocket_origin: bool,
}

impl CorsConfig {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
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
        let mut unique = HashSet::with_capacity(self.allow_origins.len());
        for origin in &self.allow_origins {
            validate_origin(origin)?;
            if !unique.insert(origin) {
                return Err(section_error("cors.allow_origins contains a duplicate"));
            }
        }
        Ok(())
    }

    /// WebSocket Origin 与 CSRF 的跨源白名单；`*` 只放宽 CORS 响应头，不放宽这两道门禁。
    pub(crate) fn explicit_origins(&self) -> Vec<String> {
        self.allow_origins
            .iter()
            .filter(|origin| origin.as_str() != "*")
            .cloned()
            .collect()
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
