use axum::body::Body;
use axum::http::Response;
use tower_governor::GovernorError;

const REJECT_METRIC: &str = "kxed_security_reject_total";

#[derive(Clone, Copy)]
pub(crate) enum Reject {
    BodyLimit,
    RateLimit,
    Timeout,
    ForwardedHeader,
    WebsocketOrigin,
}

impl Reject {
    fn label(self) -> &'static str {
        match self {
            Reject::BodyLimit => "body_limit",
            Reject::RateLimit => "rate_limit",
            Reject::Timeout => "timeout",
            Reject::ForwardedHeader => "forwarded_header",
            Reject::WebsocketOrigin => "websocket_origin",
        }
    }
}

// 拒绝随流量放大，只计数不逐条写日志；每次现取 recorder，
// 这样 facade 在 plugin start 之后才装上的 recorder 也能收到。
pub(crate) fn record(reason: Reject) {
    metrics::counter!(REJECT_METRIC, "reason" => reason.label()).increment(1);
}

// forwarded 来源 key 取不到时 extractor 返回 Other；GlobalKeyExtractor 从不失败。
pub(crate) fn governor_response(error: GovernorError) -> Response<Body> {
    let reason = match error {
        GovernorError::TooManyRequests { .. } => Reject::RateLimit,
        GovernorError::UnableToExtractKey | GovernorError::Other { .. } => Reject::ForwardedHeader,
    };
    record(reason);
    error.into()
}
