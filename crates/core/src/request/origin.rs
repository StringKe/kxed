//! 请求对外来源（协议 + 规范化主机 + 端口）提取器：协议优先采信权威 [`RequestScheme`]，严禁盲信未授信转发头。

use crate::handler::AppErr;
use crate::http::extract::FromRequestParts;
use crate::http::header::HOST;
use crate::http::request::Parts;
use crate::http::{Extensions, HeaderMap};
use crate::request::RequestScheme;
use kxed_utils::url::{UrlBuilder, default_port_for_scheme};
use std::fmt;
use std::net::Ipv6Addr;

const MAX_HOST_BYTES: usize = 253;
const MAX_LABEL_BYTES: usize = 63;
const INVALID_HOST_CODE: &str = "http_invalid_host";
const X_FORWARDED_HOST: &str = "x-forwarded-host";

/// 由 `SecurityPlugin` 按 `security.trusted_proxy.trust_forwarded_host` 授信并校验后写入请求扩展的规范化对外主机。
/// 业务代码与同源校验器仅读取该扩展，绝不直接盲信原始 `X-Forwarded-Host` 头。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TrustedForwardedHost {
    host: String,
    host_without_port: String,
    port: Option<u16>,
}

impl TrustedForwardedHost {
    /// 严格解析单值 `X-Forwarded-Host` 头：缺失返回 `Ok(None)`，重复头、非 ASCII、含 CRLF/空白或非法主机名返回 400 `http_invalid_host`。
    pub fn from_headers(headers: &HeaderMap) -> Result<Option<Self>, AppErr> {
        let mut values = headers.get_all(X_FORWARDED_HOST).iter();
        let raw = match (values.next(), values.next()) {
            (None, _) => return Ok(None),
            (Some(value), None) => value
                .to_str()
                .map_err(|_| invalid_host("x-forwarded-host header must be valid ASCII"))?,
            (Some(_), Some(_)) => {
                return Err(invalid_host(
                    "duplicate x-forwarded-host headers are not allowed",
                ));
            }
        };
        let (host_without_port, port) = parse_authority(raw)?;
        let host = match port {
            Some(port) => format!("{host_without_port}:{port}"),
            None => host_without_port.clone(),
        };
        Ok(Some(Self {
            host,
            host_without_port,
            port,
        }))
    }

    /// 从请求扩展读取已授信的转发主机。
    pub fn from_extensions(extensions: &Extensions) -> Option<&Self> {
        extensions.get::<Self>()
    }

    /// 规范化后的主机与显式端口（例如 `example.com`、`example.com:8443`、`[::1]:8080`）。
    pub fn host(&self) -> &str {
        &self.host
    }

    /// 不含端口的规范化主机名（域名转小写并剥尾点；IPv6 保留方括号如 `[::1]`）。
    pub fn host_without_port(&self) -> &str {
        &self.host_without_port
    }

    /// 转发头中显式携带的端口号（如有）。
    pub fn port(&self) -> Option<u16> {
        self.port
    }
}

/// 请求的规范化对外来源（`http(s)://host[:port]`）。
/// 协议严格采信权威 [`RequestScheme`]，主机名校验拒绝 CRLF、空白、非法主机名与双 `Host` 注入。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestOrigin {
    scheme: RequestScheme,
    host: String,
    host_without_port: String,
    port: Option<u16>,
    origin: String,
}

impl RequestOrigin {
    /// 从请求头、URI authority 与扩展中解析请求来源；缺失或非法 `Host` 返回 400 `http_invalid_host`。
    pub fn from_parts(parts: &Parts) -> Result<Self, AppErr> {
        let scheme = RequestScheme::from_extensions(&parts.extensions);
        let (host_without_port, port) = extract_authority(parts, scheme)?;
        let host = match port {
            Some(port) => format!("{host_without_port}:{port}"),
            None => host_without_port.clone(),
        };
        let origin = format_origin(scheme, &host_without_port, port);
        Ok(Self {
            scheme,
            host,
            host_without_port,
            port,
            origin,
        })
    }

    /// 权威请求协议（`RequestScheme::Http` 或 `RequestScheme::Https`）。
    pub fn scheme(&self) -> RequestScheme {
        self.scheme
    }

    /// 规范化后的主机与显式端口（例如 `example.com`、`example.com:8443`、`[::1]:8080`）。
    pub fn host(&self) -> &str {
        &self.host
    }

    /// 不含端口的规范化主机名（域名转小写并剥尾点；IPv6 保留方括号如 `[::1]`）。
    pub fn host_without_port(&self) -> &str {
        &self.host_without_port
    }

    /// 请求中显式携带的端口号（如有）。
    pub fn port(&self) -> Option<u16> {
        self.port
    }

    /// 规范化来源字符串（`http(s)://host[:port]`，协议默认端口自动省略）。
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// 返回已预填 `scheme`、`host` 与显式 `port` 的 [`UrlBuilder`]。
    pub fn url_builder(&self) -> UrlBuilder {
        let mut builder = UrlBuilder::new()
            .scheme(self.scheme.as_str())
            .host(&self.host_without_port);
        if let Some(port) = self.port {
            builder = builder.port(port);
        }
        builder
    }

    /// 将相对路径或站内路径解析为基于当前来源的绝对 URL 字符串。
    pub fn resolve_path(&self, path: &str) -> String {
        let mut builder = self.url_builder();
        if !path.is_empty() {
            builder = builder.join_path(path);
        }
        builder.build()
    }
}

impl fmt::Display for RequestOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.origin)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestOrigin {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::from_parts(parts)
    }
}

fn format_origin(scheme: RequestScheme, host_without_port: &str, port: Option<u16>) -> String {
    let scheme_str = scheme.as_str();
    let default_port = default_port_for_scheme(scheme_str);
    match port {
        Some(port) if default_port != Some(port) => {
            format!("{scheme_str}://{host_without_port}:{port}")
        }
        _ => format!("{scheme_str}://{host_without_port}"),
    }
}

fn invalid_host(message: &'static str) -> AppErr {
    AppErr::bad_request(message).with_code(INVALID_HOST_CODE)
}

fn extract_authority(
    parts: &Parts,
    scheme: RequestScheme,
) -> Result<(String, Option<u16>), AppErr> {
    if let Some(forwarded) = TrustedForwardedHost::from_extensions(&parts.extensions) {
        return Ok((forwarded.host_without_port().to_owned(), forwarded.port()));
    }
    let mut values = parts.headers.get_all(HOST).iter();
    let header_auth = match (values.next(), values.next()) {
        (Some(value), None) => Some(
            value
                .to_str()
                .map_err(|_| invalid_host("host header must be valid ASCII"))?,
        ),
        (None, _) => None,
        (Some(_), Some(_)) => return Err(invalid_host("duplicate host headers are not allowed")),
    };
    let uri_auth = parts.uri.authority().map(|auth| auth.as_str());
    match (header_auth, uri_auth) {
        (Some(header), Some(uri)) => {
            let parsed_header = parse_authority(header)?;
            let parsed_uri = parse_authority(uri)?;
            let default_port = default_port_for_scheme(scheme.as_str());
            let header_port = parsed_header.1.or(default_port);
            let uri_port = parsed_uri.1.or(default_port);
            if parsed_header.0 != parsed_uri.0 || header_port != uri_port {
                return Err(invalid_host("host header does not match request authority"));
            }
            Ok(parsed_header)
        }
        (Some(header), None) => parse_authority(header),
        (None, Some(uri)) => parse_authority(uri),
        (None, None) => Err(invalid_host("host header is required")),
    }
}

/// 解析并规范化 HTTP authority（`host[:port]` 或 `[ipv6][:port]`）：域名转小写并剥尾点，IPv6 规范化为 `[addr]`，拒绝非法字符、裸 IPv6 与 `:0` 端口。
pub fn parse_authority(authority: &str) -> Result<(String, Option<u16>), AppErr> {
    if authority.is_empty()
        || authority
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || matches!(b, b'@' | b'/' | b'?' | b'#' | b'\\'))
    {
        return Err(invalid_host("invalid host header"));
    }
    if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err(invalid_host("unclosed IPv6 literal in host header"));
        };
        let bracketed = &authority[..=end];
        let rest = &authority[end + 1..];
        let port = match rest {
            "" => None,
            _ => {
                let digits = rest
                    .strip_prefix(':')
                    .ok_or_else(|| invalid_host("invalid trailing characters after IPv6 host"))?;
                Some(parse_port(digits)?)
            }
        };
        return Ok((parse_ipv6(bracketed)?, port));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((left, right)) if !left.contains(':') => (left, Some(parse_port(right)?)),
        Some(_) => return Err(invalid_host("bare IPv6 address must be bracketed")),
        None => (authority, None),
    };
    Ok((parse_host_name(host)?, port))
}

fn parse_ipv6(bracketed: &str) -> Result<String, AppErr> {
    let inner = bracketed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| invalid_host("invalid IPv6 host"))?;
    let addr = inner
        .parse::<Ipv6Addr>()
        .map_err(|_| invalid_host("invalid IPv6 address in host header"))?;
    Ok(format!("[{addr}]"))
}

fn parse_host_name(raw: &str) -> Result<String, AppErr> {
    let text = raw.strip_suffix('.').unwrap_or(raw);
    if text.is_empty() || text.len() > MAX_HOST_BYTES {
        return Err(invalid_host("invalid hostname length"));
    }
    let valid = text.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_LABEL_BYTES
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    });
    if !valid {
        return Err(invalid_host("invalid hostname characters"));
    }
    Ok(text.to_ascii_lowercase())
}

fn parse_port(digits: &str) -> Result<u16, AppErr> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_host("invalid port in host header"));
    }
    let port = digits
        .parse::<u16>()
        .map_err(|_| invalid_host("port out of range in host header"))?;
    if port == 0 {
        return Err(invalid_host("port 0 is not allowed in host header"));
    }
    Ok(port)
}

#[cfg(test)]
#[path = "origin_tests.rs"]
mod origin_tests;
