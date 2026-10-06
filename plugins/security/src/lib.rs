//! 为 kxed public request graph 集成 Tower HTTP security policy。

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(feature = "redis")]
const _: () = fred::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML; // 上游 fred 没有这个常量：漏配 [patch.crates-io] 时在这里编译失败。

mod body_limit;
mod config;
mod csrf;
mod forwarded;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod layer;
mod origin;
mod plugin;
mod preflight;
mod rate;
mod reject;
mod route_rate;
mod same_origin;
#[cfg(feature = "redis")]
mod shared_rate;

pub use config::{
    CorsConfig, CsrfConfig, RateLimitBackendKind, RateLimitConfig, RouteRateLimitConfig,
    SecurityConfig, SecurityHeadersConfig, TrustedProxyConfig, TrustedProxyPolicy,
};
pub use plugin::{SecurityCapability, SecurityPlugin};
pub use reject::{SecurityMetrics, SecurityReject};

#[cfg(test)]
mod tests;
