use crate::site_mount::SiteMountError;
use kxed_core::http::header::HOST;
use kxed_core::http::{HeaderMap, Uri};
use std::net::Ipv6Addr;

/// 登记用的主机名：裸域名或 `[IPv6]`，不接受端口、协议、路径与通配符；统一转小写。
pub(crate) fn normalize_binding_host(raw: &str) -> Result<String, SiteMountError> {
    let host = raw.trim();
    if host.is_empty() {
        return Err(SiteMountError::Host("host must not be empty".to_owned()));
    }
    if host
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(SiteMountError::Host(format!(
            "host {raw:?} must not contain whitespace or control characters"
        )));
    }
    if host.contains("://")
        || host.contains('/')
        || host.contains('\\')
        || host.contains('?')
        || host.contains('#')
        || host.contains('@')
        || host.contains('*')
    {
        return Err(SiteMountError::Host(format!(
            "host {raw:?} must be a bare host name without scheme, path, or wildcards"
        )));
    }
    if let Some(inner) = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        let address: Ipv6Addr = inner.parse().map_err(|_| {
            SiteMountError::Host(format!(
                "host {raw:?} is not a valid IPv6 literal (expected \"[::1]\")"
            ))
        })?;
        return Ok(format!("[{address}]"));
    }
    if host.contains(':') {
        return Err(SiteMountError::Host(format!(
            "host {raw:?} must not include a port (ports on incoming requests are stripped automatically)"
        )));
    }
    if host.ends_with('.') {
        return Err(SiteMountError::Host(format!(
            "host {raw:?} must not end with a dot"
        )));
    }
    validate_hostname(host, raw).map(|()| host.to_ascii_lowercase())
}

fn validate_hostname(host: &str, raw: &str) -> Result<(), SiteMountError> {
    if host.len() > 253 {
        return Err(SiteMountError::Host(format!(
            "host {raw:?} is longer than 253 bytes"
        )));
    }
    for label in host.split('.') {
        let valid = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        if !valid {
            return Err(SiteMountError::Host(format!(
                "host {raw:?} is not a valid host name (expected a bare host like \"demo.example.com\")"
            )));
        }
    }
    Ok(())
}

/// 入站请求的 Host：优先 `Host` 头，其次 URI authority；去掉端口、尾点并转小写，非法或缺失返回 `None`。
pub(crate) fn request_host(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    let mut values = headers.get_all(HOST).iter();
    let raw = match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().ok()?,
        (None, _) => uri.authority()?.as_str(),
        (Some(_), Some(_)) => return None,
    };
    normalize_request_host(raw)
}

pub(crate) fn normalize_request_host(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty()
        || value
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return None;
    }
    let bare = if let Some(rest) = value.strip_prefix('[') {
        let end = rest.find(']')?;
        let tail = &rest[end + 1..];
        if !tail.is_empty() && !tail.starts_with(':') {
            return None;
        }
        format!("[{}]", &rest[..end])
    } else if let Some((host, port)) = value.rsplit_once(':') {
        if host.contains(':') || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        host.to_owned()
    } else {
        value.to_owned()
    };
    let bare = bare.strip_suffix('.').unwrap_or(&bare).to_owned();
    normalize_binding_host(&bare).ok()
}
