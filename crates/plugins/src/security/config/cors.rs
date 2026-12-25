use super::{section_error, validate_header};
use kxed_core::ConfigError;
use kxed_core::http::HeaderName;
use serde::Deserialize;
use std::collections::HashSet;
use url::Url;

const MAX_CORS_ORIGINS: usize = 128;
const MAX_CORS_HEADERS: usize = 64;
const MAX_ORIGIN_BYTES: usize = 2_048;
const MAX_EXEMPT_PATHS: usize = 64;

/// `security.cors` 配置：控制允许跨源访问的 `Origin` 列表、凭据携带、请求头白名单与 WebSocket 握手同源校验。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct CorsConfig {
    /// 允许跨源访问的 WHATWG 规范化 `Origin` 列表（最多 128 项；`["*"]` 不可与 `allow_credentials` 或显式源混用）。
    #[serde(default)]
    pub allow_origins: Vec<String>,
    /// 是否允许跨源请求携带 Cookie 与认证头（默认 `false`）。
    pub allow_credentials: bool,
    /// 是否强制校验 WebSocket 握手 `Origin` 必须同源或命中 `allow_origins`（默认 `true`）。
    pub enforce_websocket_origin: bool,
    /// 豁免 WebSocket 握手 `Origin` 校验的精确路径列表（用于非浏览器服务端长连接端点，最多 64 项，仅精确匹配）。
    #[serde(default)]
    pub websocket_origin_exempt_paths: Vec<String>,
    /// 整个绕过 CORS 层的路径前缀列表（按段边界匹配，最多 64 项）：命中的响应不带 `Vary: Origin` 与 `Access-Control-Allow-*`，
    /// 用于带内容哈希的静态资源目录，避免 CDN 按 `Origin` 分裂缓存。
    #[serde(default)]
    pub exempt_path_prefixes: Vec<String>,
    /// 整个绕过 CORS 层的精确路径列表（仅精确匹配规范化路径，最多 64 项）：命中的响应不带 `Vary: Origin` 与 `Access-Control-Allow-*`，
    /// 用于 `/sw.js`、`/manifest.webmanifest` 等根目录静态单文件。
    #[serde(default)]
    pub exempt_paths: Vec<String>,
    /// 跨源预检允许的请求头名称列表（不支持 `*`，最多 64 项）。
    pub allow_headers: Vec<String>,
}

impl CorsConfig {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        self.header_names()?;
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
        validate_paths(
            "websocket_origin_exempt_paths",
            &self.websocket_origin_exempt_paths,
        )?;
        validate_paths("exempt_path_prefixes", &self.exempt_path_prefixes)?;
        validate_paths("exempt_paths", &self.exempt_paths)?;
        Ok(())
    }

    /// 提取排除 `"*"` 后的显式 `Origin` 白名单，供 WebSocket 握手与无状态 CSRF 判定共享。
    pub(crate) fn explicit_origins(&self) -> Vec<String> {
        self.allow_origins
            .iter()
            .filter(|origin| origin.as_str() != "*")
            .cloned()
            .collect()
    }

    pub(crate) fn header_names(&self) -> Result<Vec<HeaderName>, ConfigError> {
        if self.allow_headers.len() > MAX_CORS_HEADERS {
            return Err(section_error(format!(
                "cors.allow_headers must contain at most {MAX_CORS_HEADERS} entries"
            )));
        }
        let mut names = Vec::with_capacity(self.allow_headers.len());
        for (index, raw) in self.allow_headers.iter().enumerate() {
            let name = HeaderName::from_bytes(raw.as_bytes())
                .ok()
                .filter(|_| raw != "*")
                .ok_or_else(|| {
                    section_error(format!(
                        "cors.allow_headers[{index}] must be an HTTP header name token; `*` is not accepted"
                    ))
                })?;
            if names.contains(&name) {
                return Err(section_error(format!(
                    "cors.allow_headers[{index}] duplicates `{}`",
                    name.as_str()
                )));
            }
            names.push(name);
        }
        Ok(names)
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
    // 要求配置项与浏览器发送的 WHATWG ASCII Origin 序列化形式完全一致，以支持运行期逐字节精确匹配。
    let serialized = url.origin().ascii_serialization();
    if serialized != origin {
        return Err(section_error(format!(
            "cors.allow_origins entries must be serialized HTTP origins without path, query, fragment, user info, default port, or uppercase letters; write `{serialized}`"
        )));
    }
    validate_header("cors.allow_origins", origin)
}

fn validate_paths(field: &str, paths: &[String]) -> Result<(), ConfigError> {
    if paths.len() > MAX_EXEMPT_PATHS {
        return Err(section_error(format!(
            "cors.{field} must contain at most {MAX_EXEMPT_PATHS} entries"
        )));
    }
    let mut unique = HashSet::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        if !kxed_core::is_path_rule(path) || path == "/" {
            return Err(section_error(format!(
                "cors.{field}[{index}] must be a non-root canonical path without trailing slash, dot segments, or percent escapes"
            )));
        }
        if !unique.insert(path) {
            return Err(section_error(format!("cors.{field} contains a duplicate")));
        }
    }
    Ok(())
}
