use axum::http::header::HOST;
use axum::http::{HeaderMap, Uri};
use kxed_core::RequestScheme;
use kxed_utils::codec::encode_url_component;
#[cfg(any(feature = "livecell-fly", test))]
use kxed_utils::net::format_host_port;
use kxed_utils::net::{
    is_loopback_host, is_loopback_or_link_local, is_private_ip, matches_cidr, parse_cidr_or_ip,
    strip_ipv6_brackets,
};
use std::net::{IpAddr, Ipv6Addr};

const MAX_REDIRECT_BYTES: usize = 2_048;

pub(crate) fn build_sso_login_redirect(login_url: &str, next: Option<&str>) -> String {
    let Some(next) = next else {
        return login_url.to_owned();
    };
    let sep = if login_url.contains('?') { '&' } else { '?' };
    format!("{login_url}{sep}next={}", encode_url_component(next))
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
        if is_cidr_rule(trimmed) {
            return host
                .parse::<IpAddr>()
                .is_ok_and(|ip| matches_cidr(ip, trimmed).unwrap_or(false));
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

fn is_cidr_rule(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.contains('/') && !trimmed.contains('[') && parse_cidr_or_ip(trimmed).is_ok()
}

/// 判断规则项是否为仅限 `KXED_ENV=local` 的私网关键字（`"private"`）或 CIDR 规则。
#[cfg(any(feature = "livecell-fly", test))]
pub(crate) fn is_local_only_allowed_host(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.eq_ignore_ascii_case("private") || is_cidr_rule(trimmed)
}

fn is_private_host(host: &str) -> bool {
    if is_loopback_host(host) {
        return true;
    }
    strip_ipv6_brackets(host)
        .parse::<IpAddr>()
        .is_ok_and(|ip| is_private_ip(ip) || is_loopback_or_link_local(ip))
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
#[cfg(any(feature = "livecell-fly", test))]
pub(crate) fn rewrite_url_host(url: &str, new_host: &str) -> Option<String> {
    let uri = Uri::try_from(url).ok()?;
    let scheme = uri.scheme_str()?;
    let authority = uri.authority()?;
    let normalized = normalize_host(new_host);
    let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("");
    match authority.port_u16() {
        Some(port) => Some(format!(
            "{scheme}://{}{path_and_query}",
            format_host_port(normalized, port)
        )),
        None => Some(format!(
            "{scheme}://{}{path_and_query}",
            format_uri_host(normalized)
        )),
    }
}

pub(crate) fn normalize_host(host: &str) -> &str {
    strip_ipv6_brackets(host)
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
