use crate::SecurityMetrics;
use axum::extract::Request;
use axum::http::header::FORWARDED;
use axum::http::{HeaderMap, HeaderName};
use axum::middleware::Next;
use axum::response::Response;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// 与 `kxed_core::forwarded_client` 读取的头一致。
const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");
const X_REAL_IP: HeaderName = HeaderName::from_static("x-real-ip");
const X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");
const WARN_EVERY: Duration = Duration::from_secs(60);

static ANCHOR: OnceLock<Instant> = OnceLock::new();
static NEXT_WARN: AtomicU64 = AtomicU64::new(0);

const PEER_POLICY: &str = "security: requests carry X-Forwarded-For, X-Real-IP or Forwarded but security.trusted_proxy.policy keys rate limits on the connecting peer; behind a reverse proxy that overwrites these headers set security.trusted_proxy.policy = \"forwarded_headers\"; when clients connect directly the headers are client-supplied and kxed_security_forwarded_header_ignore_total counts them";
const UNTRUSTED_PEER: &str = "security: requests carry X-Forwarded-For, X-Real-IP or Forwarded from a connecting peer outside security.trusted_proxy.cidrs, so they are keyed on that peer; if the peer is one of your proxies add its network to security.trusted_proxy.cidrs, otherwise the headers are client-supplied and kxed_security_forwarded_header_ignore_total counts them";

/// 策略按连接对端计 key 时带转发头的请求：放行但计数，反向代理之后漏配会让全站共用代理 IP 一个桶。
pub(crate) async fn observe(metrics: SecurityMetrics, request: Request, next: Next) -> Response {
    if carries_forwarded(request.headers()) {
        ignore_forwarded_headers(&metrics, PEER_POLICY);
    }
    next.run(request).await
}

pub(crate) fn carries_forwarded(headers: &HeaderMap) -> bool {
    [FORWARDED, X_FORWARDED_FOR, X_REAL_IP]
        .iter()
        .any(|name| headers.contains_key(name))
}

/// 终止 TLS 的那一层代理写在最左，多个同名头按出现顺序拼成一个列表；取第一个非空值，不是文本时为 `None`。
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

/// `trusted_proxy.cidrs` 漏写了某一层代理时，经它进来的全部请求塌进一个限流桶，这里让运维看得到。
pub(crate) fn record_untrusted_peer(metrics: &SecurityMetrics) {
    ignore_forwarded_headers(metrics, UNTRUSTED_PEER);
}

fn ignore_forwarded_headers(metrics: &SecurityMetrics, message: &'static str) {
    metrics.record_forwarded_header_ignore();
    warn_ignored(message);
}

/// 每个进程每 60 秒至多一条：转发头随每个请求出现，逐条日志没有增量信息。
fn warn_ignored(message: &'static str) {
    let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
    let due = NEXT_WARN.load(Ordering::Acquire);
    if now < due
        || NEXT_WARN
            .compare_exchange(
                due,
                now + WARN_EVERY.as_secs(),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
    {
        return;
    }
    tracing::warn!("{message}");
}
