//! 外置 WAF/CDN 回源秘钥头校验守卫，防止绕过上游边缘节点直连源站 IP。

use super::Guard;
use crate::security::{SecurityMetrics, SecurityRejectReason, TrustedProxyConfig, trace};
use axum::extract::Request;
use axum::http::{HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use kxed_core::debug_trace::TraceSeverity;
use std::sync::Arc;

/// 标记当前请求已通过 `OriginSecretGuard` 校验，供内层转发头守卫核验授信条件。
#[derive(Clone, Copy, Debug)]
pub(crate) struct OriginSecretVerified;

/// 位于最外层安全响应头之后的回源秘钥校验守卫：对全部候选秘钥执行无早停定长 HMAC-SHA256 常量时间比对，通过前剥离该敏感请求头，不匹配或缺失返回 403。
pub(crate) struct OriginSecretGuard {
    header: HeaderName,
    hmac_key: [u8; 32],
    digests: Arc<[[u8; 32]]>,
    metrics: SecurityMetrics,
}

impl OriginSecretGuard {
    pub(crate) fn new(config: &TrustedProxyConfig, metrics: SecurityMetrics) -> Option<Self> {
        let (header, secrets) = config.origin_secret_set()?;
        let mut hmac_key = [0u8; 32];
        kxed_utils::crypto::fill_random_bytes(&mut hmac_key)
            .expect("OS CSPRNG must provide origin secret HMAC key");
        let digests = secrets
            .iter()
            .map(|secret| kxed_utils::crypto::hmac_sha256(&hmac_key, secret))
            .collect::<Arc<[_]>>();
        Some(Self {
            header,
            hmac_key,
            digests,
            metrics,
        })
    }

    fn verify(&self, candidate: &[u8]) -> bool {
        let candidate_digest = kxed_utils::crypto::hmac_sha256(&self.hmac_key, candidate);
        let mut matched = 0u8;
        for expected in self.digests.iter() {
            matched |= u8::from(kxed_utils::crypto::is_constant_time_eq(
                &candidate_digest,
                expected,
            ));
        }
        matched != 0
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
            (Some(value), None) => self.verify(value.as_bytes()),
            _ => false,
        };
        if matched {
            request.headers_mut().remove(&self.header);
            request.extensions_mut().insert(OriginSecretVerified);
            return Ok(());
        }
        self.metrics.record(SecurityRejectReason::OriginSecret);
        trace::record_decision(
            "origin_secret",
            "Reject",
            "origin_secret",
            || self.header.as_str().to_owned(),
            TraceSeverity::Warn,
        );
        Err(Box::new(
            AppErr::new(StatusCode::FORBIDDEN, "origin verification failed")
                .with_code("http_origin_verification_failed")
                .into_response(),
        ))
    }
}
