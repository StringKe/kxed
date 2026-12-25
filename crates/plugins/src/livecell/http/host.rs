//! `LivecellPlugin::with_host` / `with_hosts` 的精确域名规范化、请求 Host 提取与路由隔离分发。

use axum::Router;
use axum::extract::Request;
use axum::http::Method;
use axum::http::header::HOST;
use axum::response::{IntoResponse, Response};
use futures_util::future::BoxFuture;
use kxed_core::{AppErr, claims_reserved_http_path, parse_authority};
use std::collections::HashSet;
use std::convert::Infallible;
use std::future::Future;
use std::net::Ipv6Addr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_service::Service;

const MAX_HOST_BYTES: usize = 253;
const MAX_LABEL_BYTES: usize = 63;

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

/// `LivecellPlugin::with_host` / `with_hosts` 登记的后台主机集合；空集合表示未限制主机（全部主机都算后台）。
#[derive(Clone, Debug, Default)]
pub(crate) struct AdminHosts {
    hosts: Arc<HashSet<String>>,
}

impl AdminHosts {
    pub(crate) fn new(hosts: HashSet<String>) -> Self {
        Self {
            hosts: Arc::new(hosts),
        }
    }

    pub(crate) fn is_global(&self) -> bool {
        self.hosts.is_empty()
    }

    pub(crate) fn names(&self) -> HashSet<String> {
        (*self.hosts).clone()
    }

    /// 请求是否落在后台主机上；未限制主机时恒为 `true`，Host 缺失或不合法时为 `false`。
    #[cfg(feature = "auth")]
    pub(crate) fn allows<B>(&self, request: &axum::http::Request<B>) -> bool {
        if self.hosts.is_empty() {
            return true;
        }
        matches!(extract_request_host(request), Ok(Some(host)) if self.hosts.contains(&host))
    }
}

/// 将 Livecell 路由树按精确 Host 集合挂载到主路由前：
/// 命中任一后台 Host 时优先由 `livecell` 处理，未命中的路径（如 `/admin*` 301、`/api/*` 与应用自有路由）回退 `fallback` 主路由；
/// 非后台 Host 跳过 `livecell` 直接交由 `fallback`，且不可触达 Livecell 端点。
pub(crate) fn mount_hosts(
    hosts: HashSet<String>,
    endpoint: String,
    livecell: Router,
    fallback: Router,
) -> Router {
    if claims_reserved_http_path(&fallback) {
        return fallback;
    }
    // `livecell` 已套用 CSP/cookie layer；在此后挂 `fallback_service(fallback)` 可让未命中路径原样回退主路由，不被 Livecell CSP 污染。
    let fallback = kxed_core::report_matched_route(fallback);
    let admin = kxed_core::report_matched_route(livecell).fallback_service(fallback.clone());
    Router::new().fallback_service(HostLivecellService {
        hosts: Arc::new(hosts),
        endpoint: Arc::from(endpoint.trim_end_matches('/')),
        admin,
        fallback,
    })
}

#[derive(Clone)]
struct HostLivecellService {
    hosts: Arc<HashSet<String>>,
    endpoint: Arc<str>,
    admin: Router,
    fallback: Router,
}

impl Service<Request> for HostLivecellService {
    type Response = Response;
    type Error = Infallible;
    type Future = HostLivecellFuture;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        match extract_request_host(&request) {
            Err(error) => HostLivecellFuture::Immediate(Some(
                AppErr::bad_request(error.message()).into_response(),
            )),
            Ok(Some(req_host)) if self.hosts.contains(&req_host) => {
                // `GET {endpoint}`（WebSocket 升级与能力发现）经 `WsRoutes` 挂在主路由，不能被 `livecell` 的 POST/QUERY 路由拦成 405。
                if matches!(*request.method(), Method::GET | Method::HEAD)
                    && request.uri().path() == self.endpoint.as_ref()
                {
                    let mut fallback = self.fallback.clone();
                    return HostLivecellFuture::Forwarded(Box::pin(fallback.call(request)));
                }
                let mut admin = self.admin.clone();
                HostLivecellFuture::Forwarded(Box::pin(admin.call(request)))
            }
            Ok(_) => {
                if request.uri().path() == self.endpoint.as_ref() {
                    return HostLivecellFuture::Immediate(Some(
                        AppErr::not_found().into_response(),
                    ));
                }
                let mut fallback = self.fallback.clone();
                HostLivecellFuture::Forwarded(Box::pin(fallback.call(request)))
            }
        }
    }
}

enum HostLivecellFuture {
    Immediate(Option<Response>),
    Forwarded(BoxFuture<'static, Result<Response, Infallible>>),
}

impl Future for HostLivecellFuture {
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut() {
            Self::Immediate(response) => Poll::Ready(Ok(response
                .take()
                .expect("HostLivecellFuture polled after completion"))),
            Self::Forwarded(future) => future.as_mut().poll(context),
        }
    }
}

fn extract_request_host<B>(
    request: &axum::http::Request<B>,
) -> Result<Option<String>, HostHeaderError> {
    let mut values = request.headers().get_all(HOST).iter();
    let header_auth = match (values.next(), values.next()) {
        (Some(value), None) => {
            let text = value.to_str().map_err(|_| HostHeaderError::Malformed)?;
            Some(parse_authority(text).map_err(|_| HostHeaderError::Malformed)?)
        }
        (None, _) => None,
        (Some(_), Some(_)) => return Err(HostHeaderError::MultipleHeaders),
    };
    let uri_auth = match request.uri().authority() {
        Some(authority) => {
            Some(parse_authority(authority.as_str()).map_err(|_| HostHeaderError::Malformed)?)
        }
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
