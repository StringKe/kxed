//! 外置 WAF/CDN 回源秘钥头校验守卫，防止绕过上游边缘节点直连源站 IP。

use super::Guard;
use crate::security::{SecurityMetrics, SecurityRejectReason, TrustedProxyConfig};
use axum::extract::Request;
use axum::http::{HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use std::sync::Arc;

/// 位于最外层安全响应头之后的回源秘钥校验守卫：使用常量时间字节比对核验自定义请求头，不匹配或缺失返回 403。
pub(crate) struct OriginSecretGuard {
    header: HeaderName,
    secret: Arc<[u8]>,
    metrics: SecurityMetrics,
}

impl OriginSecretGuard {
    pub(crate) fn new(config: &TrustedProxyConfig, metrics: SecurityMetrics) -> Option<Self> {
        let (header, secret) = config.origin_secret_pair()?;
        Some(Self {
            header,
            secret,
            metrics,
        })
    }
}

impl Guard for OriginSecretGuard {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if let axum::http::header::Entry::Occupied(mut entry) =
            request.headers_mut().entry(&self.header)
        {
            for value in entry.iter_mut() {
                value.set_sensitive(true);
            }
        }
        let mut values = request.headers().get_all(&self.header).iter();
        let matched = match (values.next(), values.next()) {
            (Some(value), None) => constant_time_eq(value.as_bytes(), &self.secret),
            _ => false,
        };
        if matched {
            return Ok(());
        }
        self.metrics.record(SecurityRejectReason::OriginSecret);
        Err(Box::new(
            AppErr::new(StatusCode::FORBIDDEN, "origin verification failed")
                .with_code("security_origin_verification_failed")
                .into_response(),
        ))
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&lhs, &rhs) in left.iter().zip(right.iter()) {
        diff |= lhs ^ rhs;
    }
    std::hint::black_box(diff) == 0
}
