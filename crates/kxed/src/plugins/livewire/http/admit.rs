//! 转发准入的 key 推导与拒绝响应：客户端可控 header 只在运维声明可信时参与分桶。

use super::super::forward::{Admission, AdmissionRejected, LivewireForward};
use super::retry_after;
use axum::http::{HeaderMap, StatusCode};
use std::sync::Arc;

/// 限流 key 的来源顺序：运维显式声明 forwarded 可信时才读 X-Forwarded-For，
/// 否则退回请求自带的 page/session token。客户端能伪造 token，但伪造只会换到
/// 另一个定长桶，既不放大内存也不绕过整体并发闸。
pub(crate) async fn admit(
    forward: &Arc<LivewireForward>,
    headers: &HeaderMap,
) -> Result<Admission, AdmissionRejected> {
    forward.admit(admission_source(forward, headers)).await
}

fn admission_source<'a>(forward: &Arc<LivewireForward>, headers: &'a HeaderMap) -> Option<&'a str> {
    if forward.trusts_forwarded() {
        if let Some(client) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').next())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(client);
        }
    }
    headers
        .get("x-kxed-page")
        .or_else(|| headers.get(axum::http::header::COOKIE))
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
}

pub(crate) fn rejection_response(rejected: &AdmissionRejected) -> axum::response::Response {
    match rejected {
        AdmissionRejected::Inflight => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        AdmissionRejected::Rate => retry_after(StatusCode::TOO_MANY_REQUESTS),
    }
}
