use crate::same_origin::{listed, same_origin};
use crate::{SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::header::{COOKIE, ORIGIN};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

const SEC_FETCH_SITE: &str = "sec-fetch-site";

/// 无状态的 Fetch Metadata 加 Origin 判定。两者都缺时只放行不带 Cookie 的请求：
/// 会话 cookie 名由各 plugin 决定，按名单判定会漏，而带 cookie 的非浏览器客户端可以补发同源 Origin。
pub(crate) async fn guard(
    allowed: Arc<Vec<String>>,
    metrics: SecurityMetrics,
    request: Request,
    next: Next,
) -> Response {
    if !is_safe(request.method()) && !permitted(&request, &allowed) {
        metrics.record(SecurityRejectReason::Csrf);
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

fn is_safe(method: &Method) -> bool {
    matches!(
        method,
        &Method::GET | &Method::HEAD | &Method::OPTIONS | &Method::TRACE
    )
}

fn permitted(request: &Request, allowed: &[String]) -> bool {
    let headers = request.headers();
    let origin = headers.get(ORIGIN);
    let listed_origin = origin.is_some_and(|origin| listed(origin, allowed));
    if let Some(site) = headers.get(SEC_FETCH_SITE) {
        let site = site.as_bytes();
        return site.eq_ignore_ascii_case(b"same-origin")
            || site.eq_ignore_ascii_case(b"none")
            || listed_origin;
    }
    let Some(origin) = origin else {
        return !headers.contains_key(COOKIE);
    };
    listed_origin || same_origin(origin, headers, request.uri())
}
