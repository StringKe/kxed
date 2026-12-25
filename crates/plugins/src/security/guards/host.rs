//! `security.trusted_hosts` 主机名白名单校验与规范化主机名解析，拦截未授权 `Host` 头并防止重定向地址注入。

use super::Guard;
use crate::security::{SecurityMetrics, SecurityRejectReason, trace};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::HOST;
use axum::response::{IntoResponse, Response};
use kxed_core::debug_trace::TraceSeverity;
use kxed_core::{AppErr, TrustedForwardedHost, parse_authority};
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

    pub(crate) fn allows(&self, host: &str) -> bool {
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

/// 解析并规范化请求主机名：优先读取已授信转发主机，否则读取唯一 `Host` 头或 URI authority；两者并存时要求主机与端口一致。
pub(crate) fn request_host<B>(request: &axum::http::Request<B>) -> Option<String> {
    if let Some(forwarded) = TrustedForwardedHost::from_extensions(request.extensions()) {
        return Some(forwarded.host_without_port().to_owned());
    }
    let mut values = request.headers().get_all(HOST).iter();
    let header_auth = match (values.next(), values.next()) {
        (Some(value), None) => Some(value.to_str().ok()?),
        (None, _) => None,
        (Some(_), Some(_)) => return None,
    };
    let uri_auth = request.uri().authority().map(|auth| auth.as_str());
    match (header_auth, uri_auth) {
        (Some(header), Some(uri)) => {
            let (host, port) = parse_authority(header).ok()?;
            let (uri_host, uri_port) = parse_authority(uri).ok()?;
            (host == uri_host && port == uri_port).then_some(host)
        }
        (Some(header), None) => parse_authority(header).ok().map(|(host, _)| host),
        (None, Some(uri)) => parse_authority(uri).ok().map(|(host, _)| host),
        (None, None) => None,
    }
}

/// 位于限流层外侧的主机白名单守卫：被拒请求返回 400 `http_host_denied` 且不消耗限流配额。
pub(crate) struct HostGuard {
    pub(crate) hosts: TrustedHosts,
    pub(crate) metrics: SecurityMetrics,
}

impl Guard for HostGuard {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        let host = request_host(request);
        if host.as_deref().is_some_and(|host| self.hosts.allows(host)) {
            return Ok(());
        }
        self.metrics.record(SecurityRejectReason::Host);
        trace::record_decision(
            "host",
            "Reject",
            "host",
            || host.unwrap_or_else(|| "<missing>".to_owned()),
            TraceSeverity::Warn,
        );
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
