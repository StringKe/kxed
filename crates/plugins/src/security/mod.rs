//! HTTP 与 WebSocket 边界安全策略、可信代理解析及内存/Redis 限流插件。

mod config;
mod ctx;
mod exempt;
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
#[cfg(feature = "security-redis")]
mod shared_rate;
mod trace;
pub(crate) use crate::sync;

pub use config::{
    CorsConfig, CspPreset, CsrfConfig, HttpsRedirectConfig, RateLimitBackendKind, RateLimitConfig,
    RateLimitFailurePolicy, RouteRateLimitConfig, SecurityConfig, SecurityHeadersConfig,
    TrustedProxyConfig, TrustedProxyPolicy,
};
pub use ctx::AppCtxRateLimiter;
pub use exempt::{CorsExemptPaths, CsrfExemptPaths, SecurityPipelineHooks, WsOriginExemptPaths};
#[cfg(feature = "web-ssr")]
pub(crate) use plugin::EffectiveDefaultCsp;
pub use plugin::{SecurityCapability, SecurityPlugin};
pub use rate_limiter::{
    RateBudget, RateLimitError, RateLimiter, RateQuota, RateQuotaError, RateStatus,
};
pub use reject::{SecurityMetrics, SecurityRejectReason};

#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
