//! `security.trusted_hosts`：请求的主机名不在白名单里时 400。主机名的解析也供 HTTPS 跳转拼 `Location` 使用，
//! 只接受主机名字符与 IP 字面量，拼出的地址不会因 `#`、`@`、`/` 指向别的站点。

use crate::{SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::header::HOST;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use std::net::Ipv6Addr;
use std::sync::Arc;

const MAX_HOST_BYTES: usize = 253;
const MAX_LABEL_BYTES: usize = 63;

/// 已校验的白名单：`Exact` 是完整主机名或 IP 字面量（IPv6 带方括号），`Suffix` 存 `.example.com`，只匹配其下的子域名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HostPattern {
    Exact(String),
    Suffix(String),
}

#[derive(Clone)]
pub(crate) struct TrustedHosts(Arc<[HostPattern]>);

impl TrustedHosts {
    /// 空表不检查；条目已由 `SecurityConfig::validate` 校验。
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

/// 白名单条目：精确主机名、IP 字面量或 `*.后缀`；不收端口、scheme、路径与其他位置的 `*`。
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

/// 请求的主机名：先取 `Host` 头，没有时取 URI authority（HTTP/2 的 `:authority`）。去掉端口与末尾的点并转成小写，
/// IPv6 写成带方括号的规范形式；多个 `Host` 头、端口不是数字或含主机名之外的字符时为 `None`。
pub(crate) fn request_host<B>(request: &axum::http::Request<B>) -> Option<String> {
    let mut values = request.headers().get_all(HOST).iter();
    let authority = match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().ok()?,
        (None, _) => request.uri().authority()?.as_str(),
        (Some(_), Some(_)) => return None,
    };
    if authority.starts_with('[') {
        let end = authority.find(']')? + 1;
        let rest = &authority[end..];
        if !(rest.is_empty() || rest.strip_prefix(':').is_some_and(is_port)) {
            return None;
        }
        return bracketed(&authority[..end]);
    }
    let host = match authority.rsplit_once(':') {
        Some((host, digits)) if is_port(digits) => host,
        Some(_) => return None,
        None => authority,
    };
    name(host.strip_suffix('.').unwrap_or(host))
}

/// 白名单在 Security stage 最前判定：被拒的请求不消耗限流额度，响应仍带安全响应头。
pub(crate) async fn guard(
    hosts: TrustedHosts,
    metrics: SecurityMetrics,
    request: Request,
    next: Next,
) -> Response {
    if request_host(&request).is_some_and(|host| hosts.allows(&host)) {
        return next.run(request).await;
    }
    metrics.record(SecurityRejectReason::Host);
    AppErr::new(
        StatusCode::BAD_REQUEST,
        "request host is not listed in security.trusted_hosts",
    )
    .with_code("http_host_denied")
    .into_response()
}

fn is_port(digits: &str) -> bool {
    !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && digits.parse::<u16>().is_ok()
}

fn bracketed(text: &str) -> Option<String> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let address = inner.parse::<Ipv6Addr>().ok()?;
    Some(format!("[{address}]"))
}

/// DNS 主机名或 IPv4 点分形式；标签允许下划线，容器网络里的服务名常带它。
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
