use super::Guard;
use crate::security::{trace, SecurityMetrics, SecurityRejectReason};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::header::CONNECTION;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::BoxError;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use kxed_core::debug_trace::TraceSeverity;
use kxed_web_site::SitePolicy;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 标记请求体流是否在读取过程中触及 `security.max_body_bytes` 上限，区分安全层拦截与业务自身返回的 413。
#[derive(Clone, Default)]
pub(crate) struct BodyLimitProbe(Arc<AtomicBool>);

impl BodyLimitProbe {
    pub(crate) fn rejected(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// 按实际读取字节流限制请求体大小：保留下游自定义 413 响应页，将其余超限错误统一改写为带 `Connection: close` 的 413。
pub(crate) struct BodyLimits {
    pub(crate) max_bytes: usize,
    pub(crate) metrics: SecurityMetrics,
}

impl Guard for BodyLimits {
    type Ctx = BodyLimitProbe;

    fn enter(&self, request: &mut Request) -> Result<BodyLimitProbe, Box<Response>> {
        let max_bytes = SitePolicy::from_extensions(request.extensions())
            .and_then(|policy| policy.security.max_body_bytes)
            .unwrap_or(self.max_bytes);
        DefaultBodyLimit::max(max_bytes).apply(request);
        let probe = BodyLimitProbe::default();
        let exceeded = probe.clone();
        let body = std::mem::take(request.body_mut());
        *request.body_mut() = Body::new(Limited::new(body, max_bytes).map_err(
            move |error: BoxError| {
                if error.is::<LengthLimitError>() {
                    exceeded.0.store(true, Ordering::Release);
                }
                error
            },
        ));
        Ok(probe)
    }

    fn leave(&self, probe: BodyLimitProbe, response: &mut Response) {
        if !probe.rejected() {
            return;
        }
        if response.status() != StatusCode::PAYLOAD_TOO_LARGE {
            *response = too_large();
        }
        self.metrics.record(SecurityRejectReason::BodyLimit);
        trace::record_decision(
            "body_limit",
            "Reject",
            "body_limit",
            || format!("max_bytes={}", self.max_bytes),
            TraceSeverity::Warn,
        );
    }
}

fn too_large() -> Response {
    let mut response = (
        StatusCode::PAYLOAD_TOO_LARGE,
        "HTTP request body exceeds security.max_body_bytes",
    )
        .into_response();
    response
        .headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    response
}
