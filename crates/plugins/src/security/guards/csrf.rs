use super::client_ip::ForwardedClient;
use super::Guard;
use crate::security::{SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// 无状态跨站写请求拦截守卫，复用 `kxed_core` 的 `Sec-Fetch-Site` 与 `Origin` 判定逻辑。
pub(crate) struct Csrf {
    pub(crate) allowed: Arc<Vec<String>>,
    pub(crate) scheme_resolver: Option<ForwardedClient>,
    pub(crate) metrics: SecurityMetrics,
}

impl Guard for Csrf {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if !kxed_core::is_safe(request.method()) {
            let scheme = match &self.scheme_resolver {
                Some(resolver) => resolver.scheme(request),
                None => kxed_core::RequestScheme::from_extensions(request.extensions()),
            };
            if !kxed_core::accepts_with_scheme(
                request.headers(),
                request.uri(),
                &self.allowed,
                Some(scheme),
            ) {
                self.metrics.record(SecurityRejectReason::Csrf);
                return Err(Box::new(StatusCode::FORBIDDEN.into_response()));
            }
        }
        Ok(())
    }
}
