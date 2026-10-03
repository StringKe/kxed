use axum::http::header::HOST;
use axum::http::{HeaderMap, HeaderValue, Uri};
use url::Url;

/// 只比 host 与端口不比 scheme：入口代理终止 TLS 时 Origin 是 https，应用看到的请求是 http。
pub(crate) fn same_origin(origin: &HeaderValue, headers: &HeaderMap, uri: &Uri) -> bool {
    let Some(origin) = origin
        .to_str()
        .ok()
        .and_then(|value| Url::parse(value).ok())
    else {
        return false;
    };
    let (Some(origin_host), Some(origin_port)) =
        (origin.host_str(), origin.port_or_known_default())
    else {
        return false;
    };
    let authority = headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .or_else(|| uri.authority().map(|authority| authority.as_str()));
    let Some((host, port)) = authority.and_then(split_authority) else {
        return false;
    };
    host.eq_ignore_ascii_case(origin_host)
        && match port {
            Some(port) => port == origin_port,
            None => origin.port().is_none(),
        }
}

pub(crate) fn listed(origin: &HeaderValue, allowed: &[String]) -> bool {
    allowed
        .iter()
        .any(|candidate| candidate.as_bytes() == origin.as_bytes())
}

fn split_authority(authority: &str) -> Option<(&str, Option<u16>)> {
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']')? + 1;
        (&authority[..end], authority[end..].strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    match port {
        Some(port) => Some((host, Some(port.parse().ok()?))),
        None => Some((host, None)),
    }
}
