//! `security.trusted_hosts` 主机名白名单校验与规范化主机名解析，拦截未授权 `Host` 头并防止重定向地址注入。

use super::Guard;
use crate::security::{SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::header::HOST;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use std::net::Ipv6Addr;
use std::sync::Arc;

const MAX_HOST_BYTES: usize = 253;
const MAX_LABEL_BYTES: usize = 63;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HostPattern {
    Exact(String),
    Suffix(String),
}

#[derive(Clone)]
pub(crate) struct TrustedHosts(Arc<[HostPattern]>);

impl TrustedHosts {
    pub(crate) fn new(entries: &[String]) -> Option<Self> {
        let patterns = entries
            .iter()
            .map(|entry| pattern(entry).expect("validated security.trusted_hosts entry"))
            .collect::<Arc<[_]>>();
        (!patterns.is_empty()).then_some(Self(patterns))
    }

    fn allows(&self, host: &str) -> bool {
        self.0.iter().any(|pattern| match pattern {
            HostPattern::Exact(exact) => host == exact,
            HostPattern::Suffix(suffix) => host.ends_with(suffix.as_str()),
        })
    }
}

/// 解析白名单条目：仅接受精确主机名、IP 字面量或 `*.后缀`，拒绝携带协议头、端口、路径及其他位置通配符的输入。
pub(crate) fn pattern(entry: &str) -> Option<HostPattern> {
    if let Some(suffix) = entry.strip_prefix("*.") {
        let suffix = name(suffix)?;
        return Some(HostPattern::Suffix(format!(".{suffix}")));
    }
    if let Ok(address) = entry.parse::<Ipv6Addr>() {
        return Some(HostPattern::Exact(format!("[{address}]")));
    }
    let host = if entry.starts_with('[') {
        bracketed(entry)?
    } else {
        name(entry)?
    };
    Some(HostPattern::Exact(host))
}

/// 解析并规范化请求主机名：优先读取唯一 `Host` 头，缺失时读取 URI authority；两者并存时要求主机与端口一致。
pub(crate) fn request_host<B>(request: &axum::http::Request<B>) -> Option<String> {
    let mut values = request.headers().get_all(HOST).iter();
    let header_auth = match (values.next(), values.next()) {
        (Some(value), None) => Some(value.to_str().ok()?),
        (None, _) => None,
        (Some(_), Some(_)) => return None,
    };
    let uri_auth = request.uri().authority().map(|auth| auth.as_str());
    match (header_auth, uri_auth) {
        (Some(header), Some(uri)) => {
            let (host, port) = parse_authority(header)?;
            let (uri_host, uri_port) = parse_authority(uri)?;
            (host == uri_host && port == uri_port).then_some(host)
        }
        (Some(header), None) => parse_authority(header).map(|(host, _)| host),
        (None, Some(uri)) => parse_authority(uri).map(|(host, _)| host),
        (None, None) => None,
    }
}

fn parse_authority(authority: &str) -> Option<(String, Option<u16>)> {
    if authority.starts_with('[') {
        let end = authority.find(']')? + 1;
        let rest = &authority[end..];
        let port = match rest {
            "" => None,
            _ => Some(parse_port(rest.strip_prefix(':')?)?),
        };
        return Some((bracketed(&authority[..end])?, port));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, digits)) => (host, Some(parse_port(digits)?)),
        None => (authority, None),
    };
    Some((name(host.strip_suffix('.').unwrap_or(host))?, port))
}

fn parse_port(digits: &str) -> Option<u16> {
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

/// 位于限流层外侧的主机白名单守卫：被拒请求返回 400 `http_host_denied` 且不消耗限流配额。
pub(crate) struct HostGuard {
    pub(crate) hosts: TrustedHosts,
    pub(crate) metrics: SecurityMetrics,
}

impl Guard for HostGuard {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if request_host(request).is_some_and(|host| self.hosts.allows(&host)) {
            return Ok(());
        }
        self.metrics.record(SecurityRejectReason::Host);
        Err(Box::new(
            AppErr::new(
                StatusCode::BAD_REQUEST,
                "request host is not listed in security.trusted_hosts",
            )
            .with_code("http_host_denied")
            .into_response(),
        ))
    }
}

fn bracketed(text: &str) -> Option<String> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let address = inner.parse::<Ipv6Addr>().ok()?;
    Some(format!("[{address}]"))
}

fn name(text: &str) -> Option<String> {
    if text.is_empty() || text.len() > MAX_HOST_BYTES {
        return None;
    }
    let valid = text.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_LABEL_BYTES
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    });
    valid.then(|| text.to_ascii_lowercase())
}
