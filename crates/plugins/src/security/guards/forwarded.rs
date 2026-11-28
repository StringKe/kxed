#[cfg(not(all(kxed_loom, test)))]
use super::warn_rate::WarnRate;
use super::Guard;
use crate::security::SecurityMetrics;
use axum::extract::Request;
use axum::http::header::FORWARDED;
use axum::http::{HeaderMap, HeaderName};
use axum::response::Response;
#[cfg(not(all(kxed_loom, test)))]
use std::sync::OnceLock;
#[cfg(not(all(kxed_loom, test)))]
use std::time::{Duration, Instant};

const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");
const X_REAL_IP: HeaderName = HeaderName::from_static("x-real-ip");
const X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");
#[cfg(not(all(kxed_loom, test)))]
const WARN_EVERY: Duration = Duration::from_secs(60);

#[cfg(not(all(kxed_loom, test)))]
static ANCHOR: OnceLock<Instant> = OnceLock::new();
#[cfg(not(all(kxed_loom, test)))]
static NEXT_WARN: WarnRate = WarnRate::new();

const PEER_POLICY: &str = "security: requests carry X-Forwarded-For, X-Real-IP or Forwarded but security.trusted_proxy.policy keys rate limits on the connecting peer; behind a reverse proxy that overwrites these headers set security.trusted_proxy.policy = \"forwarded_headers\"; when clients connect directly the headers are client-supplied and kxed_security_forwarded_header_ignore_total counts them";
const UNTRUSTED_PEER: &str = "security: requests carry X-Forwarded-For, X-Real-IP or Forwarded from a connecting peer outside security.trusted_proxy.cidrs, so they are keyed on that peer; if the peer is one of your proxies add its network to security.trusted_proxy.cidrs, otherwise the headers are client-supplied and kxed_security_forwarded_header_ignore_total counts them";

/// 按连接对端提取来源时观测请求携带的代理转发头：放行请求但累加指标并限频告警，辅助发现反向代理漏配。
pub(crate) struct ObserveForwarded(pub(crate) SecurityMetrics);

impl Guard for ObserveForwarded {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if carries_forwarded(request.headers()) {
            ignore_forwarded_headers(&self.0, PEER_POLICY);
        }
        Ok(())
    }
}

pub(crate) fn carries_forwarded(headers: &HeaderMap) -> bool {
    [FORWARDED, X_FORWARDED_FOR, X_REAL_IP]
        .iter()
        .any(|name| headers.contains_key(name))
}

/// 读取首个非空的 `X-Forwarded-Proto` 字段值（由终止 TLS 的最外层代理写入）。
pub(crate) fn forwarded_proto(headers: &HeaderMap) -> Option<&str> {
    for value in headers.get_all(X_FORWARDED_PROTO) {
        let first = value
            .to_str()
            .ok()?
            .split(',')
            .map(str::trim)
            .find(|proto| !proto.is_empty());
        if first.is_some() {
            return first;
        }
    }
    None
}

pub(crate) fn record_untrusted_peer(metrics: &SecurityMetrics) {
    ignore_forwarded_headers(metrics, UNTRUSTED_PEER);
}

fn ignore_forwarded_headers(metrics: &SecurityMetrics, message: &'static str) {
    metrics.record_forwarded_header_ignore();
    warn_ignored(message);
}

fn warn_ignored(message: &'static str) {
    #[cfg(not(all(kxed_loom, test)))]
    {
        let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
        if NEXT_WARN.admit(now, WARN_EVERY.as_secs()) {
            tracing::warn!("{message}");
        }
    }
    #[cfg(all(kxed_loom, test))]
    let _ = message;
}
