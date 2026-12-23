//! 按规范化请求 Host 分发到独立路由树：命中已注册 Host 只在该子树内匹配，绝不回退默认路由树。

use super::host_pattern::HostPatternMatcher;
use crate::AppErr;
use axum::extract::Request;
use axum::http::header::HOST;
use axum::response::{IntoResponse, Response};
use axum::Router as AxumRouter;
use futures_util::future::BoxFuture;
use kxed_core::{
    claims_reserved_http_path, parse_authority as parse_core_authority, report_matched_route,
    TrustedForwardedHost,
};
use kxed_web_site::HostCaptures;
use parking_lot::Mutex;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::net::Ipv6Addr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_service::Service;

const MAX_LABEL_BYTES: usize = 63;

/// 请求 `Host` 头或 HTTP/2 `:authority` 解析失败原因，均映射为 400 Bad Request。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostHeaderError {
    MultipleHeaders,
    Malformed,
    AuthorityMismatch,
}

impl HostHeaderError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::MultipleHeaders => "request contains multiple Host headers",
            Self::Malformed => "request contains an invalid Host header",
            Self::AuthorityMismatch => "request Host header does not match URI authority",
        }
    }
}

/// 校验并规范化静态注册或配置绑定的 Host：不区分大小写，IPv6 统一为 `[addr]`，拒绝空串、空白、端口、路径、协议头与通配符。
pub(crate) fn normalize_host_binding(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("host must not be empty".to_owned());
    }
    if raw
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(format!(
            "host {raw:?} must not contain whitespace or control characters"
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
            "host {raw:?} must be a bare host name without scheme, path, query, or userinfo"
        ));
    }
    if raw.contains('*') {
        return Err(format!(
            "host {raw:?} must be an exact host name without wildcards"
        ));
    }
    if raw.starts_with('[') {
        return parse_core_authority(raw)
            .ok()
            .filter(|(_, port)| port.is_none())
            .map(|(host, _)| host)
            .ok_or_else(|| {
                format!(
                    "host {raw:?} is not a valid IPv6 literal (do not include a port, for example \"[::1]\")"
                )
            });
    }
    if let Ok(address) = raw.parse::<Ipv6Addr>() {
        return Ok(format!("[{address}]"));
    }
    if raw.contains(':') {
        return Err(format!(
            "host {raw:?} must not include a port (ports on incoming requests are stripped automatically)"
        ));
    }
    if raw.ends_with('.') {
        return Err(format!(
            "host {raw:?} is not a valid host name (expected a bare host like \"ingest.example.com\")"
        ));
    }
    parse_core_authority(raw)
        .ok()
        .filter(|(_, port)| port.is_none())
        .map(|(host, _)| host)
        .ok_or_else(|| {
            format!(
                "host {raw:?} is not a valid host name (expected a bare host like \"ingest.example.com\")"
            )
        })
}

/// 提取并规范化入站请求的 Host：优先采信已验证的 [`TrustedForwardedHost`]，否则支持 HTTP/1.1 `Host` 头与 HTTP/2 `:authority`。
/// 多个 `Host` 头、畸形值或 `Host` 与 `:authority` 不一致均返回错误；两者皆缺失时返回 `Ok(None)` 以回退默认路由树。
pub(crate) fn extract_request_host<B>(
    request: &axum::http::Request<B>,
) -> Result<Option<String>, HostHeaderError> {
    if let Some(forwarded) = TrustedForwardedHost::from_extensions(request.extensions()) {
        return Ok(Some(forwarded.host_without_port().to_owned()));
    }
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
    parse_core_authority(authority).map_err(|_| HostHeaderError::Malformed)
}

pub(super) fn parse_host_label(label: &str) -> Option<String> {
    let valid = !label.is_empty()
        && label.len() <= MAX_LABEL_BYTES
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    valid.then(|| label.to_ascii_lowercase())
}

/// 域名路由分发器：持有已固化状态（`with_state(())`）的精确 Host 映射表与有序泛域名模式表。
#[derive(Clone)]
pub(crate) struct HostDispatch {
    hosts: Arc<HashMap<String, AxumRouter>>,
    patterns: Arc<Vec<(HostPatternMatcher, AxumRouter)>>,
}

impl HostDispatch {
    pub(crate) fn from_trees(
        exact: impl IntoIterator<Item = (String, AxumRouter)>,
        patterns: impl IntoIterator<Item = (HostPatternMatcher, AxumRouter)>,
    ) -> Option<Self> {
        let hosts: HashMap<String, AxumRouter> = exact
            .into_iter()
            .map(|(host, router)| (host, report_matched_route(router.with_state(()))))
            .collect();
        let mut patterns: Vec<(HostPatternMatcher, AxumRouter)> = patterns
            .into_iter()
            .map(|(matcher, router)| (matcher, report_matched_route(router.with_state(()))))
            .collect();
        patterns.sort_by_key(|(matcher, _)| Reverse(matcher.literal_count()));
        (!hosts.is_empty() || !patterns.is_empty()).then(|| Self {
            hosts: Arc::new(hosts),
            patterns: Arc::new(patterns),
        })
    }

    /// 将域名分发器挂在路由匹配最前（`fallback_service`），避免默认路由树先匹配污染 `UrlParams`/`MatchedPath`。
    /// 若 `default` 自身抢占了保留路径，原样返回交由下游 `claims_reserved_http_path` 统一报错拦截。
    pub(crate) fn wrap(self, default: AxumRouter) -> AxumRouter {
        if claims_reserved_http_path(&default) {
            return default;
        }
        AxumRouter::new().fallback_service(HostDispatchService {
            default: report_matched_route(default.with_state(())),
            hosts: self.hosts,
            patterns: self.patterns,
        })
    }
}

/// `RuntimeViewPlugin` 在低 rank `ApplicationHooks` 注册的延迟槽位，由 `TransportPlugin::start` 填入生效的 `HostDispatch`。
/// 没有注册任何生效的 Host 路由树时保持为空，`pipeline.apply` 原样返回路由图，零额外开销。
#[derive(Clone, Default)]
pub(crate) struct HostDispatchSlot {
    dispatch: Arc<Mutex<Option<HostDispatch>>>,
}

impl HostDispatchSlot {
    pub(crate) fn set(&self, dispatch: Option<HostDispatch>) {
        *self.dispatch.lock() = dispatch;
    }

    pub(crate) fn take(&self) -> Option<HostDispatch> {
        self.dispatch.lock().take()
    }
}

#[derive(Clone)]
struct HostDispatchService {
    default: AxumRouter,
    hosts: Arc<HashMap<String, AxumRouter>>,
    patterns: Arc<Vec<(HostPatternMatcher, AxumRouter)>>,
}

impl Service<Request> for HostDispatchService {
    type Response = Response;
    type Error = Infallible;
    type Future = HostDispatchFuture;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        match extract_request_host(&request) {
            Err(error) => HostDispatchFuture::Rejected(Some(
                AppErr::bad_request(error.message()).into_response(),
            )),
            Ok(Some(host)) => {
                if let Some(target) = self.hosts.get(&host) {
                    let mut target = target.clone();
                    return HostDispatchFuture::Forwarded(Box::pin(target.call(request)));
                }
                for (matcher, target) in self.patterns.iter() {
                    if request.extensions().get::<HostCaptures>().is_some() {
                        if matcher.matches_host(&host) {
                            let mut target = target.clone();
                            return HostDispatchFuture::Forwarded(Box::pin(target.call(request)));
                        }
                    } else if let Some(params) = matcher.extract(&host) {
                        request.extensions_mut().insert(params);
                        let mut target = target.clone();
                        return HostDispatchFuture::Forwarded(Box::pin(target.call(request)));
                    }
                }
                let mut default = self.default.clone();
                HostDispatchFuture::Forwarded(Box::pin(default.call(request)))
            }
            Ok(None) => {
                let mut default = self.default.clone();
                HostDispatchFuture::Forwarded(Box::pin(default.call(request)))
            }
        }
    }
}

enum HostDispatchFuture {
    Rejected(Option<Response>),
    Forwarded(BoxFuture<'static, Result<Response, Infallible>>),
}

impl Future for HostDispatchFuture {
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut() {
            Self::Rejected(response) => Poll::Ready(Ok(response
                .take()
                .expect("HostDispatchFuture polled after completion"))),
            Self::Forwarded(future) => future.as_mut().poll(context),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_port_domain_matches_the_nonzero_u16_range() {
        for host in ["a.example", "localhost", "[::1]", "[2001:db8::3]"] {
            let request = |authority: &str| {
                axum::http::Request::builder()
                    .header(HOST, authority)
                    .body(())
                    .unwrap()
            };
            assert_eq!(
                extract_request_host(&request(host)).unwrap().as_deref(),
                Some(host)
            );
            for text in ["", "0", "00", "00000", "1", "10", "8080", "65535", "65536"] {
                let input = format!("{host}:{text}");
                let result = extract_request_host(&request(&input));
                if text.parse::<std::num::NonZeroU16>().is_ok() {
                    assert_eq!(result.unwrap().as_deref(), Some(host), "{input}");
                } else {
                    assert!(result.is_err(), "{input}");
                }
            }
        }
    }
}
