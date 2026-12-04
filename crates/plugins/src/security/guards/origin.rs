use super::client_ip::ForwardedClient;
use super::Guard;
use crate::security::{SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::header::{CONNECTION, ORIGIN, UPGRADE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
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
        if is_websocket_upgrade(request.headers())
            && !is_exempt_path(&self.exempt_paths, request.uri().path())
            && !origin_is_allowed(request, &self.allowed, self.scheme_resolver.as_ref())
        {
            self.metrics.record(SecurityRejectReason::WebsocketOrigin);
            return Err(Box::new(StatusCode::FORBIDDEN.into_response()));
        }
        Ok(())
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
    listed
        || kxed_core::is_same_origin_with_scheme(
            origin,
            request.headers(),
            request.uri(),
            Some(scheme),
        )
}

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    let connection = headers
        .get(CONNECTION)
        .and_then(|value| value.to_str().ok());
    let upgrade = headers.get(UPGRADE).and_then(|value| value.to_str().ok());
    let requests_upgrade = connection.is_some_and(|value| {
        value
            .split(',')
            .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    });
    requests_upgrade && upgrade.is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}
