use axum::body::Body;
use axum::http::Response;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tower_governor::GovernorError;

const REJECT_METRIC: &str = "kxed_security_reject_total";

/// `kxed_security_reject_total` 的 `reason` 标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityReject {
    BodyLimit,
    RateLimit,
    Timeout,
    ForwardedHeader,
    WebsocketOrigin,
}

impl SecurityReject {
    pub(crate) const ALL: [Self; 5] = [
        Self::BodyLimit,
        Self::RateLimit,
        Self::Timeout,
        Self::ForwardedHeader,
        Self::WebsocketOrigin,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BodyLimit => "body_limit",
            Self::RateLimit => "rate_limit",
            Self::Timeout => "timeout",
            Self::ForwardedHeader => "forwarded_header",
            Self::WebsocketOrigin => "websocket_origin",
        }
    }
}

/// 拒绝随流量放大，只计数不逐条写日志；plugin start 时发布到 `AppState`，由 host 的固定 renderer 输出。
#[derive(Clone, Debug, Default)]
pub struct SecurityMetrics(Arc<[AtomicU64; 5]>);

impl SecurityMetrics {
    pub(crate) fn record(&self, reason: SecurityReject) {
        self.0[reason as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub fn rejects(&self, reason: SecurityReject) -> u64 {
        self.0[reason as usize].load(Ordering::Relaxed)
    }

    pub fn render_metrics(&self) -> String {
        render(|reason| self.rejects(reason))
    }

    pub fn idle_metrics() -> String {
        render(|_| 0)
    }

    // forwarded 来源 key 取不到时 extractor 返回 Other；GlobalKeyExtractor 从不失败。
    pub(crate) fn governor_response(&self, error: GovernorError) -> Response<Body> {
        let reason = match error {
            GovernorError::TooManyRequests { .. } => SecurityReject::RateLimit,
            GovernorError::UnableToExtractKey | GovernorError::Other { .. } => {
                SecurityReject::ForwardedHeader
            }
        };
        self.record(reason);
        error.into()
    }
}

fn render(value: impl Fn(SecurityReject) -> u64) -> String {
    let mut output = format!("# TYPE {REJECT_METRIC} counter\n");
    for reason in SecurityReject::ALL {
        let _ = writeln!(
            output,
            "{REJECT_METRIC}{{reason=\"{}\"}} {}",
            reason.as_str(),
            value(reason)
        );
    }
    output
}
