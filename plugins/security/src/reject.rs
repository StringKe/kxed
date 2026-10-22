use axum::body::Body;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Response, StatusCode};
use axum::response::IntoResponse;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tower_governor::GovernorError;

const REJECT_METRIC: &str = "kxed_security_reject_total";
const REJECT_HELP: &str =
    "Requests rejected by the security plugin before reaching a handler, by reason.";
const CLUSTERED_METRIC: &str = "kxed_security_rate_limit_process_local_clustered";
const CLUSTERED_HELP: &str =
    "1 when the security plugin counts rate limits per process in a clustered process.";
const FORWARDED_HEADER_IGNORE_METRIC: &str = "kxed_security_forwarded_header_ignore_total";
const FORWARDED_HEADER_IGNORE_HELP: &str = "Requests carrying X-Forwarded-For, X-Real-IP or Forwarded that are keyed on the connecting peer: security.trusted_proxy.policy is unset or peer, or the peer is outside security.trusted_proxy.cidrs.";
const RATE_LIMIT_AFTER: &str = "x-ratelimit-after";
const REASONS: usize = 7;

/// `kxed_security_reject_total` 的 `reason` 标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SecurityRejectReason {
    BodyLimit,
    RateLimit,
    ForwardedHeader,
    WebsocketOrigin,
    Csrf,
    /// 共享限流计数的 Redis 出错或超过 `security.rate_limit.backend_timeout`，或进程内分档计数表已满。
    RateBackend,
    /// 请求的主机名不在 `security.trusted_hosts` 里。
    Host,
}

impl SecurityRejectReason {
    pub(crate) const ALL: [Self; REASONS] = [
        Self::BodyLimit,
        Self::RateLimit,
        Self::ForwardedHeader,
        Self::WebsocketOrigin,
        Self::Csrf,
        Self::RateBackend,
        Self::Host,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BodyLimit => "body_limit",
            Self::RateLimit => "rate_limit",
            Self::ForwardedHeader => "forwarded_header",
            Self::WebsocketOrigin => "websocket_origin",
            Self::Csrf => "csrf",
            Self::RateBackend => "rate_backend",
            Self::Host => "host",
        }
    }
}

/// 拒绝随流量放大，只计数不逐条写日志；plugin start 时发布到 `AppState`，由 host 的固定 renderer 输出。
#[derive(Clone, Debug, Default)]
pub struct SecurityMetrics(Arc<Counters>);

#[derive(Debug, Default)]
struct Counters {
    rejects: [AtomicU64; REASONS],
    process_local_clustered: AtomicBool,
    forwarded_header_ignores: AtomicU64,
}

impl SecurityMetrics {
    pub(crate) fn record(&self, reason: SecurityRejectReason) {
        self.0.rejects[reason as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_forwarded_header_ignore(&self) {
        self.0
            .forwarded_header_ignores
            .fetch_add(1, Ordering::Relaxed);
    }

    /// 按连接对端计 key 却带转发头的请求数；非零通常说明进程在反向代理之后却没设 `forwarded_headers`，
    /// 或 `trusted_proxy.cidrs` 漏写了某一层代理。
    pub fn forwarded_header_ignore_total(&self) -> u64 {
        self.0.forwarded_header_ignores.load(Ordering::Relaxed)
    }

    pub(crate) fn mark_process_local_clustered(&self) {
        self.0
            .process_local_clustered
            .store(true, Ordering::Relaxed);
    }

    pub fn reject_total(&self, reason: SecurityRejectReason) -> u64 {
        self.0.rejects[reason as usize].load(Ordering::Relaxed)
    }

    /// 进程内限流计数所在的进程已加入集群，整体上限按进程数放大。
    pub fn is_process_local_clustered(&self) -> bool {
        self.0.process_local_clustered.load(Ordering::Relaxed)
    }

    pub fn render_metrics(&self) -> String {
        render(
            |reason| self.reject_total(reason),
            self.is_process_local_clustered(),
            self.forwarded_header_ignore_total(),
        )
    }

    pub fn idle_metrics() -> String {
        render(|_| 0, false, 0)
    }

    // forwarded 来源 key 取不到时 extractor 返回 Other；对端 key 从不失败。
    pub(crate) fn governor_response(&self, error: GovernorError) -> Response<Body> {
        let error = match error {
            GovernorError::TooManyRequests { wait_time, headers } => {
                self.record(SecurityRejectReason::RateLimit);
                too_many_requests(wait_time, headers.unwrap_or_default())
            }
            GovernorError::UnableToExtractKey | GovernorError::Other { .. } => {
                self.record(SecurityRejectReason::ForwardedHeader);
                error
            }
        };
        error.into()
    }
}

/// 分档限流与全局限流给出同一形状的 429。
pub(crate) fn too_many_requests_response(truncated_secs: u64) -> Response<Body> {
    too_many_requests(truncated_secs, HeaderMap::new()).into()
}

/// 计数不可用时拒绝而不是放行：Redis 出错时放行会让每个进程各自无限额，进程内分档计数表满时放行会让
/// 填满表的一方绕过分档额度，与 forwarded header 失效时的 503 同一原则。
pub(crate) fn rate_backend_unavailable(metrics: &SecurityMetrics) -> Response<Body> {
    metrics.record(SecurityRejectReason::RateBackend);
    (StatusCode::SERVICE_UNAVAILABLE, [(RETRY_AFTER, "1")]).into_response()
}

/// governor 把亚秒等待截断成整秒，rps ≥ 1 时几乎总是 0；按截断值加一向上取整，等待提示不会偏小。
fn too_many_requests(truncated_secs: u64, mut headers: HeaderMap) -> GovernorError {
    let wait_time = truncated_secs.saturating_add(1);
    headers.insert(RETRY_AFTER, HeaderValue::from(wait_time));
    headers.insert(
        HeaderName::from_static(RATE_LIMIT_AFTER),
        HeaderValue::from(wait_time),
    );
    GovernorError::TooManyRequests {
        wait_time,
        headers: Some(headers),
    }
}

fn render(
    value: impl Fn(SecurityRejectReason) -> u64,
    process_local_clustered: bool,
    forwarded_header_ignores: u64,
) -> String {
    let mut output =
        format!("# HELP {REJECT_METRIC} {REJECT_HELP}\n# TYPE {REJECT_METRIC} counter\n");
    for reason in SecurityRejectReason::ALL {
        let _ = writeln!(
            output,
            "{REJECT_METRIC}{{reason=\"{}\"}} {}",
            reason.as_str(),
            value(reason)
        );
    }
    let _ = writeln!(
        output,
        "# HELP {CLUSTERED_METRIC} {CLUSTERED_HELP}\n# TYPE {CLUSTERED_METRIC} gauge\n{CLUSTERED_METRIC} {}",
        u8::from(process_local_clustered)
    );
    let _ = writeln!(
        output,
        "# HELP {FORWARDED_HEADER_IGNORE_METRIC} {FORWARDED_HEADER_IGNORE_HELP}\n# TYPE {FORWARDED_HEADER_IGNORE_METRIC} counter\n{FORWARDED_HEADER_IGNORE_METRIC} {forwarded_header_ignores}"
    );
    output
}
