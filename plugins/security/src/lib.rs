//! 为 kxed public request graph 集成 Tower HTTP security policy。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod body_limit;
mod client_ip;
mod config;
mod csrf;
mod ctx;
mod forwarded;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod host;
mod https_redirect;
mod keyed_counter;
mod layer;
mod origin;
mod plugin;
mod preflight;
mod rate;
mod rate_limiter;
mod reject;
mod route_rate;
mod same_origin;
#[cfg(feature = "storage-redis")]
mod shared_rate;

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
