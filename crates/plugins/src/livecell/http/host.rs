//! `LivecellPlugin::with_host` 的精确域名规范化、请求 Host 提取与路由隔离分发。

use axum::extract::{OriginalUri, Request};
use axum::http::header::HOST;
use axum::http::{StatusCode, Uri};
use axum::middleware::{from_fn, Next};
use axum::response::IntoResponse;
use axum::Router;
use kxed_core::{claims_reserved_http_path, AppErr};
use std::net::Ipv6Addr;
use std::sync::Arc;

const MAX_HOST_BYTES: usize = 253;
const MAX_LABEL_BYTES: usize = 63;
const INTERNAL_HOST_PREFIX: &str = "/__kxed_livecell_host";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostHeaderError {
    MultipleHeaders,
    Malformed,
    AuthorityMismatch,
}

impl HostHeaderError {
    fn message(self) -> &'static str {
        match self {
            Self::MultipleHeaders => "request contains multiple Host headers",
            Self::Malformed => "request contains an invalid Host header",
            Self::AuthorityMismatch => "request Host header does not match URI authority",
        }
    }
}

/// 校验并规范化绑定的静态域名：不区分大小写，IPv6 统一为 `[addr]`，拒绝空串、空白、端口、路径、协议头与通配符。
pub(crate) fn normalize_host(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("livecell host must not be empty".to_owned());
    }
    if raw
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(format!(
            "livecell host {raw:?} must not contain whitespace or control characters"
        ));
    }
    if raw.contains("://")
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains('?')
        || raw.contains('#')
        || raw.contains('@')
    {
        return Err(format!(
            "livecell host {raw:?} must be a bare host name without scheme, path, query, or userinfo"
        ));
    }
    if raw.contains('*') {
        return Err(format!(
            "livecell host {raw:?} must be an exact host name without wildcards"
        ));
    }
    if raw.starts_with('[') {
        return parse_bracketed_ipv6(raw).ok_or_else(|| {
            format!(
                "livecell host {raw:?} is not a valid IPv6 literal (do not include a port, for example \"[::1]\")"
            )
        });
    }
    if let Ok(address) = raw.parse::<Ipv6Addr>() {
        return Ok(format!("[{address}]"));
    }
    if raw.contains(':') {
        return Err(format!(
            "livecell host {raw:?} must not include a port (ports on incoming requests are stripped automatically)"
        ));
    }
    parse_hostname(raw).ok_or_else(|| {
        format!(
            "livecell host {raw:?} is not a valid host name (expected a bare host like \"admin.example.com\")"
        )
    })
}

/// 将 Livecell 路由树按精确 Host 挂载到主路由前：命中该 Host 的请求仅由 `livecell` 处理，其余交由 `fallback`。
pub(crate) fn mount_host(host: String, livecell: Router, fallback: Router) -> Router {
    if claims_reserved_http_path(&fallback) {
        return fallback;
    }
    let host = Arc::new(host);
    let inner = Router::new()
        .nest_service(INTERNAL_HOST_PREFIX, livecell)
        .fallback_service(fallback);
    // 外层 Router 只挂 fallback_service(inner)，使 from_fn 在 inner 路由匹配前执行 URI 改写。
    Router::new()
        .fallback_service(inner)
        .layer(from_fn(move |mut request: Request, next: Next| {
            let host = Arc::clone(&host);
            async move {
                let path = request.uri().path();
                if path == INTERNAL_HOST_PREFIX
                    || path
                        .strip_prefix(INTERNAL_HOST_PREFIX)
                        .is_some_and(|rest| rest.starts_with('/'))
                {
                    return StatusCode::NOT_FOUND.into_response();
                }
                match extract_request_host(&request) {
                    Err(error) => AppErr::bad_request(error.message()).into_response(),
                    Ok(Some(req_host)) if req_host == *host => {
                        // 预先保留 OriginalUri，避免 nest 剥离前缀后把内部前缀泄漏进业务 handler。
                        if request.extensions().get::<OriginalUri>().is_none() {
                            let original = request.uri().clone();
                            request.extensions_mut().insert(OriginalUri(original));
                        }
                        let pq = request
                            .uri()
                            .path_and_query()
                            .map(|pq| pq.as_str())
                            .unwrap_or("/");
                        let prefixed = if pq.starts_with('/') {
                            format!("{INTERNAL_HOST_PREFIX}{pq}")
                        } else {
                            format!("{INTERNAL_HOST_PREFIX}/{pq}")
                        };
                        let mut parts = request.uri().clone().into_parts();
                        parts.path_and_query = Some(
                            prefixed
                                .parse()
                                .expect("prefixed path_and_query is always valid"),
                        );
                        *request.uri_mut() =
                            Uri::from_parts(parts).expect("prefixed uri is always valid");
                        next.run(request).await
                    }
                    Ok(_) => next.run(request).await,
                }
            }
        }))
}

fn extract_request_host<B>(
    request: &axum::http::Request<B>,
) -> Result<Option<String>, HostHeaderError> {
    let mut values = request.headers().get_all(HOST).iter();
    let header_auth = match (values.next(), values.next()) {
        (Some(value), None) => {
            let text = value.to_str().map_err(|_| HostHeaderError::Malformed)?;
            Some(parse_authority(text)?)
        }
        (None, _) => None,
        (Some(_), Some(_)) => return Err(HostHeaderError::MultipleHeaders),
    };
    let uri_auth = match request.uri().authority() {
        Some(authority) => Some(parse_authority(authority.as_str())?),
        None => None,
    };
    match (header_auth, uri_auth) {
        (Some((header_host, header_port)), Some((uri_host, uri_port))) => {
            if header_host == uri_host && header_port == uri_port {
                Ok(Some(header_host))
            } else {
                Err(HostHeaderError::AuthorityMismatch)
            }
        }
        (Some((header_host, _)), None) => Ok(Some(header_host)),
        (None, Some((uri_host, _))) => Ok(Some(uri_host)),
        (None, None) => Ok(None),
    }
}

fn parse_authority(authority: &str) -> Result<(String, Option<u16>), HostHeaderError> {
    if authority.is_empty() {
        return Err(HostHeaderError::Malformed);
    }
    if authority.starts_with('[') {
        let end = authority.find(']').ok_or(HostHeaderError::Malformed)? + 1;
        let rest = &authority[end..];
        let port = match rest {
            "" => None,
            _ => Some(parse_port(
                rest.strip_prefix(':').ok_or(HostHeaderError::Malformed)?,
            )?),
        };
        let host = parse_bracketed_ipv6(&authority[..end]).ok_or(HostHeaderError::Malformed)?;
        return Ok((host, port));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, digits)) => (host, Some(parse_port(digits)?)),
        None => (authority, None),
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    let host = parse_hostname(host).ok_or(HostHeaderError::Malformed)?;
    Ok((host, port))
}

fn parse_port(digits: &str) -> Result<u16, HostHeaderError> {
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(HostHeaderError::Malformed);
    }
    digits.parse().map_err(|_| HostHeaderError::Malformed)
}

fn parse_bracketed_ipv6(text: &str) -> Option<String> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let address = inner.parse::<Ipv6Addr>().ok()?;
    Some(format!("[{address}]"))
}

fn parse_hostname(text: &str) -> Option<String> {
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
