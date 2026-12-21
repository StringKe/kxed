use super::client_ip::ForwardedClient;
use super::Guard;
use crate::security::{trace, SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::header::{CONNECTION, ORIGIN, UPGRADE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::debug_trace::TraceSeverity;
use kxed_core::AppErr;
use std::collections::BTreeSet;
use std::sync::Arc;

const SEC_FETCH_SITE: &str = "sec-fetch-site";

/// 校验 WebSocket 握手请求的 `Origin` 与 `Sec-Fetch-Site`，拦截不在白名单内的跨站握手（CSWSH）。
pub(crate) struct WebsocketOrigin {
    pub(crate) allowed: Arc<Vec<String>>,
    pub(crate) exempt_paths: Arc<BTreeSet<Box<str>>>,
    pub(crate) scheme_resolver: Option<ForwardedClient>,
    pub(crate) metrics: SecurityMetrics,
}

impl Guard for WebsocketOrigin {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if !is_websocket_upgrade(request.headers()) {
            return Ok(());
        }
        let path = request.uri().path();
        if is_exempt_path(&self.exempt_paths, path) {
            trace::record_decision(
                "websocket_origin",
                "Exempt",
                "exempt_path",
                || path.to_owned(),
                TraceSeverity::Normal,
            );
            return Ok(());
        }
        if origin_is_allowed(request, &self.allowed, self.scheme_resolver.as_ref()) {
            trace::record_decision(
                "websocket_origin",
                "Allow",
                "origin_allowed",
                || path.to_owned(),
                TraceSeverity::Normal,
            );
            return Ok(());
        }
        self.metrics.record(SecurityRejectReason::WebsocketOrigin);
        trace::record_decision(
            "websocket_origin",
            "Reject",
            "websocket_origin",
            || path.to_owned(),
            TraceSeverity::Warn,
        );
        Err(Box::new(
            AppErr::new(
                StatusCode::FORBIDDEN,
                "WebSocket handshake origin is not allowed",
            )
            .with_code("http_websocket_origin_denied")
            .into_response(),
        ))
    }
}

/// 精确路径豁免：同时要求规范化路径与保留 ASCII 百分号转义的线缆路径均精确命中，防止路径穿越、编码伪装、尾斜杠或前缀混淆绕过。
fn is_exempt_path(exempt_paths: &BTreeSet<Box<str>>, raw_path: &str) -> bool {
    if exempt_paths.is_empty() {
        return false;
    }
    let Some(canonical) = kxed_core::canonical_path(raw_path) else {
        return false;
    };
    let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
        return false;
    };
    exempt_paths.contains(canonical.as_ref()) && exempt_paths.contains(wire_path.as_ref())
}

/// 缺失或重复携带 `Origin` / `Sec-Fetch-Site` 的握手一律拒绝；HTTPS 连接上的同源判定同时拒绝 `http://` 协议降级。
fn origin_is_allowed(
    request: &Request,
    allowed: &[String],
    scheme_resolver: Option<&ForwardedClient>,
) -> bool {
    let mut origins = request.headers().get_all(ORIGIN).iter();
    let Some(origin) = origins.next() else {
        return false;
    };
    if origins.next().is_some() {
        return false;
    }
    let listed = kxed_core::is_listed(origin, allowed);
    let mut sites = request.headers().get_all(SEC_FETCH_SITE).iter();
    if let Some(site) = sites.next() {
        if sites.next().is_some() {
            return false;
        }
        let bytes = site.as_bytes();
        if !bytes.eq_ignore_ascii_case(b"same-origin") && !bytes.eq_ignore_ascii_case(b"none") {
            return listed;
        }
    }
    let scheme = match scheme_resolver {
        Some(resolver) => resolver.scheme(request),
        None => kxed_core::RequestScheme::from_extensions(request.extensions()),
    };
    let trusted_host = kxed_core::TrustedForwardedHost::from_extensions(request.extensions());
    listed
        || kxed_core::is_same_origin_with_trusted_host(
            origin,
            request.headers(),
            request.uri(),
            Some(scheme),
            trusted_host,
        )
}

fn header_contains_token(
    headers: &HeaderMap,
    name: axum::http::header::HeaderName,
    expected: &[u8],
) -> bool {
    headers.get_all(name).iter().any(|value| {
        value
            .as_bytes()
            .split(|&byte| byte == b',')
            .any(|token| token.trim_ascii().eq_ignore_ascii_case(expected))
    })
}

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    header_contains_token(headers, CONNECTION, b"upgrade")
        && header_contains_token(headers, UPGRADE, b"websocket")
}

#[cfg(test)]
mod tests {
    use super::{is_websocket_upgrade, Guard, WebsocketOrigin};
    use crate::security::SecurityMetrics;
    use axum::body::Body;
    use axum::http::header::{CONNECTION, HOST, ORIGIN, UPGRADE};
    use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    #[test]
    fn detects_websocket_upgrade_across_multiple_connection_and_upgrade_headers() {
        let mut headers = HeaderMap::new();
        headers.append(CONNECTION, HeaderValue::from_static("keep-alive"));
        headers.append(CONNECTION, HeaderValue::from_static("Upgrade"));
        headers.append(UPGRADE, HeaderValue::from_static("h2c"));
        headers.append(UPGRADE, HeaderValue::from_static("WebSocket"));
        assert!(is_websocket_upgrade(&headers));

        let mut comma_headers = HeaderMap::new();
        comma_headers.append(CONNECTION, HeaderValue::from_static("keep-alive, upgrade"));
        comma_headers.append(UPGRADE, HeaderValue::from_static("foo, websocket"));
        assert!(is_websocket_upgrade(&comma_headers));

        let mut non_ws = HeaderMap::new();
        non_ws.append(CONNECTION, HeaderValue::from_static("keep-alive"));
        non_ws.append(UPGRADE, HeaderValue::from_static("h2c"));
        assert!(!is_websocket_upgrade(&non_ws));
    }

    #[test]
    fn rejects_cross_site_websocket_with_multiple_connection_headers() {
        let guard = WebsocketOrigin {
            allowed: Arc::new(vec!["https://app.example.com".to_owned()]),
            exempt_paths: Arc::new(BTreeSet::new()),
            scheme_resolver: None,
            metrics: SecurityMetrics::default(),
        };
        let mut req = Request::builder()
            .uri("/ws")
            .header(HOST, "app.example.com")
            .header(ORIGIN, "https://evil.example")
            .header(CONNECTION, "keep-alive")
            .header(CONNECTION, "Upgrade")
            .header(UPGRADE, "h2c")
            .header(UPGRADE, "websocket")
            .body(Body::empty())
            .unwrap();
        let err = guard
            .enter(&mut req)
            .expect_err("multi-header CSWSH must be rejected");
        assert_eq!(err.status(), StatusCode::FORBIDDEN);
    }
}
