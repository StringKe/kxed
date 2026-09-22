//! 转发准入的 key 推导与拒绝响应：只有不可伪造的来源才参与分桶。

use super::super::forward::{Admission, AdmissionRejected, LivecellForward};
use super::retry_after;
use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap, StatusCode};
use std::net::SocketAddr;
use std::sync::Arc;

/// 一次请求里可以参与分桶的事实。请求自带的 page/session token 不在其中：
/// 它们完全由客户端决定，轮换一个 header 就能换到另一个桶。
pub(crate) struct Caller<'a> {
    pub headers: &'a HeaderMap,
    pub subject: Option<&'a str>,
    pub peer: Option<SocketAddr>,
}

/// 限流 key 的来源顺序：运维显式声明 forwarded 可信时才读 X-Forwarded-For，
/// 其次是已认证身份的 subject，最后是连接对端地址。三者都没有时退回单一桶。
pub(crate) async fn admit(
    forward: &Arc<LivecellForward>,
    caller: Caller<'_>,
) -> Result<Admission, AdmissionRejected> {
    let source = admission_source(forward, &caller);
    forward.admit(source.as_deref()).await
}

fn admission_source(forward: &Arc<LivecellForward>, caller: &Caller<'_>) -> Option<String> {
    if forward.trusts_forwarded() {
        if let Some(client) = caller
            .headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').next())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(client.to_string());
        }
    }
    if let Some(subject) = caller.subject.filter(|value| !value.is_empty()) {
        return Some(subject.to_string());
    }
    caller.peer.map(|peer| peer.ip().to_string())
}

/// 对端地址由 HTTP 监听面的 ConnectInfo 注入；没有它（非 TCP 承载）时回落到
/// 更弱的 key，而不是采信客户端 header。
pub(crate) fn peer_addr(extensions: &Extensions) -> Option<SocketAddr> {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(peer)| *peer)
}

pub(crate) fn rejection_response(rejected: &AdmissionRejected) -> axum::response::Response {
    match rejected {
        AdmissionRejected::Inflight => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        AdmissionRejected::Rate => retry_after(StatusCode::TOO_MANY_REQUESTS),
    }
}
