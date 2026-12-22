use crate::security::trace;
use axum::body::Body;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Response, StatusCode};
use axum::response::IntoResponse;
use kxed_core::debug_trace::TraceSeverity;
use kxed_core::AppErr;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tower_governor::GovernorError;

const REJECT_METRIC: &str = "kxed_security_reject_total";
const REJECT_HELP: &str =
    "Requests rejected by the security plugin before reaching a handler, by reason.";
const CLUSTERED_METRIC: &str = "kxed_security_rate_limit_process_local_clustered";
const CLUSTERED_HELP: &str =
    "1 when the security plugin counts rate limits per process in a clustered process.";
const FORWARDED_HEADER_IGNORE_METRIC: &str = "kxed_security_forwarded_header_ignore_total";
const FORWARDED_HEADER_IGNORE_HELP: &str = "Requests carrying X-Forwarded-For, X-Real-IP or Forwarded that are keyed on the connecting peer: security.trusted_proxy.policy is unset or peer, or the peer is outside security.trusted_proxy.cidrs.";
const RATE_BACKEND_FALLBACK_METRIC: &str = "kxed_security_rate_backend_fallback_total";
const RATE_BACKEND_FALLBACK_HELP: &str =
    "Requests whose Redis rate-limit check failed or timed out and fell back to the process-local limiter.";
const RATE_LIMIT_AFTER: &str = "x-ratelimit-after";
const REASONS: usize = 8;

/// 安全层在进入业务 handler 前拒绝请求的原因分类，对应 `kxed_security_reject_total` 的 `reason` 标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SecurityRejectReason {
    /// 请求体读取超过 `security.max_body_bytes`（413）。
    BodyLimit,
    /// 触发全局或路径前缀分档限流（429）。
    RateLimit,
    /// `forwarded_headers` 策略下代理转发头缺失、超长或不可解析（503）。
    ForwardedHeader,
    /// WebSocket 握手 `Origin` 未通过同源或白名单校验（403）。
    WebsocketOrigin,
    /// 非安全 HTTP 方法未通过无状态 CSRF 校验（403）。
    Csrf,
    /// Redis 限流后端故障/超时或进程内分档限流表满载（503）。
    RateBackend,
    /// 请求主机名未命中 `security.trusted_hosts` 白名单（400）。
    Host,
    /// WAF/CDN 回源秘钥头缺失或不匹配（403）。
    OriginSecret,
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
        Self::OriginSecret,
    ];

    /// 返回指标标签使用的英文短名。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BodyLimit => "body_limit",
            Self::RateLimit => "rate_limit",
            Self::ForwardedHeader => "forwarded_header",
            Self::WebsocketOrigin => "websocket_origin",
            Self::Csrf => "csrf",
            Self::RateBackend => "rate_backend",
            Self::Host => "host",
            Self::OriginSecret => "origin_secret",
        }
    }
}

/// [`crate::security::SecurityPlugin`] 发布到 `AppState` 的边界拦截、转发头忽略与集群限流状态指标。
#[derive(Clone, Debug, Default)]
pub struct SecurityMetrics(Arc<Counters>);

#[derive(Debug, Default)]
struct Counters {
    rejects: [AtomicU64; REASONS],
    process_local_clustered: AtomicBool,
    forwarded_header_ignores: AtomicU64,
    rate_backend_fallbacks: AtomicU64,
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

    /// 携带代理转发头但因策略为 `unset`/`peer` 或连接对端不在 `trusted_proxy.cidrs` 内而按对端计数的请求总数。
    pub fn forwarded_header_ignore_total(&self) -> u64 {
        self.0.forwarded_header_ignores.load(Ordering::Relaxed)
    }

    #[cfg(feature = "security-redis")]
    pub(crate) fn record_rate_backend_fallback(&self) {
        self.0
            .rate_backend_fallbacks
            .fetch_add(1, Ordering::Relaxed);
    }

    /// Redis 共享限流不可用时按 `local` 策略退回本进程限流的累计请求数。
    pub fn rate_backend_fallback_total(&self) -> u64 {
        self.0.rate_backend_fallbacks.load(Ordering::Relaxed)
    }

    pub(crate) fn mark_process_local_clustered(&self) {
        self.0
            .process_local_clustered
            .store(true, Ordering::Relaxed);
    }

    /// 指定拒绝原因的累计拦截次数。
    pub fn reject_total(&self, reason: SecurityRejectReason) -> u64 {
        self.0.rejects[reason as usize].load(Ordering::Relaxed)
    }

    /// 当前进程是否在使用进程内限流计数器的同时处于多实例集群中。
    pub fn is_process_local_clustered(&self) -> bool {
        self.0.process_local_clustered.load(Ordering::Relaxed)
    }

    /// 渲染当前计数器的 Prometheus 文本格式指标。
    pub fn render_metrics(&self) -> String {
        render(
            |reason| self.reject_total(reason),
            self.is_process_local_clustered(),
            self.forwarded_header_ignore_total(),
            self.rate_backend_fallback_total(),
        )
    }

    /// 渲染零值基线的 Prometheus 文本格式指标。
    pub fn idle_metrics() -> String {
        render(|_| 0, false, 0, 0)
    }

    pub(crate) fn governor_response(&self, error: GovernorError) -> Response<Body> {
        match error {
            GovernorError::TooManyRequests { wait_time, headers } => {
                self.record(SecurityRejectReason::RateLimit);
                trace::record_decision(
                    "rate_limit",
                    "Limited",
                    "rate_limit",
                    || format!("retry_after={}s", wait_time.saturating_add(1)),
                    TraceSeverity::Warn,
                );
                too_many_requests(wait_time, headers.unwrap_or_default()).into()
            }
            GovernorError::UnableToExtractKey | GovernorError::Other { .. } => {
                forwarded_header_unavailable(self)
            }
        }
    }
}

pub(crate) fn too_many_requests_response(truncated_secs: u64) -> Response<Body> {
    trace::record_decision(
        "rate_limit",
        "Limited",
        "rate_limit",
        || format!("retry_after={}s", truncated_secs.saturating_add(1)),
        TraceSeverity::Warn,
    );
    too_many_requests(truncated_secs, HeaderMap::new()).into()
}

pub(crate) fn forwarded_header_unavailable(metrics: &SecurityMetrics) -> Response<Body> {
    metrics.record(SecurityRejectReason::ForwardedHeader);
    trace::record_decision(
        "forwarded_header",
        "Reject",
        "forwarded_header",
        || "missing or invalid trusted proxy header".to_owned(),
        TraceSeverity::Warn,
    );
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "trusted proxy forwarded header is missing or invalid",
    )
    .with_code("http_invalid_forwarded_header")
    .into_response()
}

pub(crate) fn rate_backend_unavailable(metrics: &SecurityMetrics) -> Response<Body> {
    metrics.record(SecurityRejectReason::RateBackend);
    trace::record_decision(
        "rate_limit",
        "Unavailable",
        "rate_backend",
        || "rate limit backend unavailable".to_owned(),
        TraceSeverity::Error,
    );
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "rate limit backend is temporarily unavailable",
    )
    .with_code("rate_limit_unavailable")
    .with_retry_after(Duration::from_secs(1))
    .into_response()
}

/// 将截断后的亚秒等待时间向上进一秒，确保 `Retry-After` 与 `x-ratelimit-after` 不会提示过早重试。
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
    rate_backend_fallbacks: u64,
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
    let _ = writeln!(
        output,
        "# HELP {RATE_BACKEND_FALLBACK_METRIC} {RATE_BACKEND_FALLBACK_HELP}\n# TYPE {RATE_BACKEND_FALLBACK_METRIC} counter\n{RATE_BACKEND_FALLBACK_METRIC} {rate_backend_fallbacks}"
    );
    output
}
