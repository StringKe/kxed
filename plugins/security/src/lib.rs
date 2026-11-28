//! HTTP 与 WebSocket 边界安全策略、可信代理解析及内存/Redis 限流插件。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod guards;
mod layer;
mod plugin;
mod rate;
mod rate_limiter;
mod reject;
mod route_rate;
#[cfg(feature = "storage-redis")]
mod shared_rate;
mod sync;

pub use config::{
    CorsConfig, CsrfConfig, HttpsRedirectConfig, RateLimitBackendKind, RateLimitConfig,
    RouteRateLimitConfig, SecurityConfig, SecurityHeadersConfig, TrustedProxyConfig,
    TrustedProxyPolicy,
};
pub use ctx::AppCtxRateLimiter;
pub use plugin::{SecurityCapability, SecurityPlugin};
pub use rate_limiter::{RateLimitError, RateLimiter, RateQuota, RateQuotaError, RateStatus};
pub use reject::{SecurityMetrics, SecurityRejectReason};

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
