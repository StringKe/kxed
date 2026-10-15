use crate::same_origin::{listed, same_origin};
use crate::{SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::header::{CONNECTION, ORIGIN, UPGRADE};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::PublicHttpGraphs;
use std::sync::Arc;

// WHY: CorsLayer 只决定响应头，浏览器的 WebSocket 握手根本不走 CORS，
// 跨源 upgrade 必须在这里按 Origin 直接拒绝，否则 allowlist 挡不住 CSWSH。
pub(crate) fn enforce(
    graphs: PublicHttpGraphs,
    allowed: Arc<Vec<String>>,
    metrics: SecurityMetrics,
) -> PublicHttpGraphs {
    graphs.layer_all(from_fn(move |request: Request, next: Next| {
        let allowed = allowed.clone();
        let metrics = metrics.clone();
        async move { guard(&allowed, &metrics, request, next).await }
    }))
}

async fn guard(
    allowed: &[String],
    metrics: &SecurityMetrics,
    request: Request,
    next: Next,
) -> Response {
    if is_websocket_upgrade(request.headers()) && !origin_is_allowed(&request, allowed) {
        metrics.record(SecurityRejectReason::WebsocketOrigin);
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

/// 缺 Origin 的握手无法区分浏览器与伪造客户端，按拒绝处理；非浏览器客户端补一个与 Host 同源的 Origin。
fn origin_is_allowed(request: &Request, allowed: &[String]) -> bool {
    let Some(origin) = request.headers().get(ORIGIN) else {
        return false;
    };
    same_origin(origin, request.headers(), request.uri()) || listed(origin, allowed)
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
