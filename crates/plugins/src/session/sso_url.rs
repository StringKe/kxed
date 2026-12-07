use axum::http::header::HOST;
use axum::http::{HeaderMap, Uri};
use kxed_core::RequestScheme;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::net::{IpAddr, Ipv6Addr};

const MAX_REDIRECT_BYTES: usize = 2_048;
const QUERY_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(crate) fn build_sso_login_redirect(login_url: &str, next: Option<&str>) -> String {
    let Some(next) = next else {
        return login_url.to_owned();
    };
    let sep = if login_url.contains('?') { '&' } else { '?' };
    format!(
        "{login_url}{sep}next={}",
        utf8_percent_encode(next, QUERY_VALUE)
    )
}

/// 解析 `login_url` 中的 `{host}` 与 `{scheme}` 占位符。
/// 含 `{host}` 时从当前请求 `Host` 提取无端口主机并严格按 `allowed_hosts`（当 `strict_origin == true`）校验，
/// 未命中或 `Host` 非法时返回 `None`，防止 Host Header Injection 与开放重定向。
pub(crate) fn resolve_sso_login_url(
    login_url: &str,
    allowed_hosts: &[String],
    headers: &HeaderMap,
    authoritative_scheme: Option<RequestScheme>,
    strict_origin: bool,
) -> Option<String> {
    let needs_host = login_url.contains("{host}");
    let needs_scheme = login_url.starts_with("{scheme}://");
    if !needs_host && !needs_scheme {
        return Some(login_url.to_owned());
    }
    let mut resolved = if let Some(rest) = login_url.strip_prefix("{scheme}://") {
        let scheme = request_scheme(headers, authoritative_scheme, "http");
        format!("{scheme}://{rest}")
    } else {
        login_url.to_owned()
    };
    if needs_host {
        let req_host = extract_request_host(headers)?;
        if strict_origin && !host_allowed(req_host, allowed_hosts) {
            return None;
        }
        let formatted = format_uri_host(req_host);
        resolved = resolved.replacen("{host}", &formatted, 1);
    }
    if resolved.contains('{') || resolved.contains('}') {
        return None;
    }
    let uri = Uri::try_from(resolved.as_str()).ok()?;
    let scheme = uri.scheme_str()?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = uri.authority()?;
    if authority.as_str().contains('@') || authority.host().is_empty() {
        return None;
    }
    Some(resolved)
}

pub(crate) fn expand_next_with_request_host(
    next: &str,
    login_url: &str,
    allowed_hosts: &[String],
    headers: &HeaderMap,
    authoritative_scheme: Option<RequestScheme>,
    strict_origin: bool,
) -> String {
    if !next.starts_with('/') || login_url.starts_with('/') {
        return next.to_owned();
    }
    let Some(host_only) = extract_request_host(headers) else {
        return next.to_owned();
    };
    if strict_origin && !host_allowed(host_only, allowed_hosts) {
        return next.to_owned();
    }
    let Some(host_header) = headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    else {
        return next.to_owned();
    };
    let default_scheme = if login_url.starts_with("https://") {
        "https"
    } else {
        "http"
    };
    let scheme = request_scheme(headers, authoritative_scheme, default_scheme);
    format!("{scheme}://{host_header}{next}")
}

/// 校验 SSO `next` 回跳地址：放行合法站内路径（排除账户路由）或 `http`/`https` 绝对地址；
/// 当 `strict_origin == true` 时强制校验主机命中 `allowed_hosts` 白名单，防止开放重定向。
pub(crate) fn validate_redirect_next(
    raw: &str,
    allowed_hosts: &[String],
    excluded_routes: &[&str],
    strict_origin: bool,
) -> Option<String> {
    if raw.is_empty()
        || raw.len() > MAX_REDIRECT_BYTES
        || raw
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\')
    {
        return None;
    }
    if raw.starts_with('/') {
        let path = kxed_core::local_return_path(raw)?;
        let route = path.split('?').next().unwrap_or(path);
        let excluded = excluded_routes.iter().any(|prefix| {
            route
                .strip_prefix(*prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        return (!excluded).then(|| path.to_owned());
    }
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return None;
    }
    let uri = Uri::try_from(raw).ok()?;
    let scheme = uri.scheme_str()?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    let host = authority.host();
    if host.is_empty() || (strict_origin && !host_allowed(host, allowed_hosts)) {
        return None;
    }
    if uri.path().split('/').any(|seg| matches!(seg, "." | "..")) {
        return None;
    }
    Some(raw.to_owned())
}

pub(crate) fn host_allowed(host: &str, allowed_hosts: &[String]) -> bool {
    let host = normalize_host(host).to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    allowed_hosts.iter().any(|entry| {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return false;
        }
        if trimmed.eq_ignore_ascii_case("private") {
            return is_private_host(&host);
        }
        if let Some((net, prefix_len)) = parse_cidr(trimmed) {
            return ip_in_cidr(&host, net, prefix_len);
        }
        let pattern = normalize_host(trimmed).to_ascii_lowercase();
        if let Some(suffix) = pattern.strip_prefix('*') {
            suffix.starts_with('.')
                && suffix.len() > 1
                && host.ends_with(suffix)
                && host.len() > suffix.len()
        } else {
            host == pattern
        }
    })
}

/// 解析 IPv4 / IPv6 CIDR（如 `192.168.0.0/16`、`100.64.0.0/10`、`fc00::/7`），纯标准库零外部依赖。
pub(crate) fn parse_cidr(value: &str) -> Option<(IpAddr, u8)> {
    let (ip_str, prefix_str) = value.trim().split_once('/')?;
    if ip_str.contains(':') && ip_str.contains('[') {
        return None;
    }
    let net: IpAddr = ip_str.parse().ok()?;
    let prefix_len: u8 = prefix_str.parse().ok()?;
    let max_bits = match net {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    };
    (prefix_len <= max_bits).then_some((net, prefix_len))
}

/// 判断规则项是否为仅限 `KXED_ENV=local` 的私网关键字（`"private"`）或 CIDR 规则。
pub(crate) fn is_local_only_allowed_host(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.eq_ignore_ascii_case("private") || parse_cidr(trimmed).is_some()
}

fn is_private_host(host: &str) -> bool {
    if host == "localhost" {
        return true;
    }
    let Ok(ip) = host.parse::<IpAddr>() else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            let is_cgnat = a == 100 && (b & 0b1100_0000) == 64;
            v4.is_loopback() || v4.is_private() || is_cgnat
        }
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn ip_in_cidr(host: &str, net: IpAddr, prefix_len: u8) -> bool {
    let Ok(addr) = host.parse::<IpAddr>() else {
        return false;
    };
    match (addr, net) {
        (IpAddr::V4(a), IpAddr::V4(n)) => {
            let mask = if prefix_len == 0 {
                0u32
            } else {
                u32::MAX << (32 - prefix_len)
            };
            (u32::from(a) & mask) == (u32::from(n) & mask)
        }
        (IpAddr::V6(a), IpAddr::V6(n)) => {
            let mask = if prefix_len == 0 {
                0u128
            } else {
                u128::MAX << (128 - prefix_len)
            };
            (u128::from(a) & mask) == (u128::from(n) & mask)
        }
        _ => false,
    }
}

/// 从请求 `Host` 头提取无端口主机名（域名、IPv4 或无方括号 IPv6）；非法或缺失时返回 `None`。
pub(crate) fn extract_request_host(headers: &HeaderMap) -> Option<&str> {
    let raw = headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)?;
    if raw.is_empty()
        || raw.bytes().any(|b| {
            b.is_ascii_control()
                || matches!(b, b' ' | b'/' | b'@' | b'?' | b'#' | b'\\' | b'{' | b'}')
        })
    {
        return None;
    }
    if let Some(bracketed) = raw.strip_prefix('[') {
        let (inner, rest) = bracketed.split_once(']')?;
        inner.parse::<Ipv6Addr>().ok()?;
        if !rest.is_empty() {
            let port = rest.strip_prefix(':')?;
            port.parse::<u16>().ok()?;
        }
        return Some(inner);
    }
    let (host, port) = match raw.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (raw, None),
    };
    if let Some(port) = port {
        port.parse::<u16>().ok()?;
    }
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return None;
    }
    Some(host)
}

/// 将绝对 `http(s)` URL 的 host 改写为 `new_host`，保留原 scheme、原端口与原 path/query。
pub(crate) fn rewrite_url_host(url: &str, new_host: &str) -> Option<String> {
    let uri = Uri::try_from(url).ok()?;
    let scheme = uri.scheme_str()?;
    let authority = uri.authority()?;
    let formatted_host = format_uri_host(normalize_host(new_host));
    let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("");
    match authority.port_u16() {
        Some(port) => Some(format!(
            "{scheme}://{formatted_host}:{port}{path_and_query}"
        )),
        None => Some(format!("{scheme}://{formatted_host}{path_and_query}")),
    }
}

pub(crate) fn normalize_host(host: &str) -> &str {
    let trimmed = host.trim();
    trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(trimmed)
}

fn format_uri_host(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

fn request_scheme<'a>(
    headers: &HeaderMap,
    authoritative_scheme: Option<RequestScheme>,
    default: &'a str,
) -> &'a str {
    match authoritative_scheme {
        Some(RequestScheme::Https) => "https",
        Some(RequestScheme::Http) => "http",
        None => {
            let forwarded_proto = headers
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(',').next())
                .map(str::trim);
            match forwarded_proto {
                Some(proto) if proto.eq_ignore_ascii_case("https") => "https",
                Some(proto) if proto.eq_ignore_ascii_case("http") => "http",
                _ => default,
            }
        }
    }
}
