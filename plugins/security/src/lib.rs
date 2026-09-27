//! 为 kxed public request graph 集成 Tower HTTP security policy。

mod body_limit;
mod config;
mod layer;
mod origin;
mod plugin;
mod preflight;
mod rate;
mod reject;

pub use config::{
    CorsConfig, RateLimitConfig, SecurityConfig, SecurityHeadersConfig, TrustedProxyConfig,
    TrustedProxyPolicy,
};
pub use plugin::{SecurityCapability, SecurityPlugin};
pub use reject::{SecurityMetrics, SecurityReject};

#[cfg(test)]
mod tests;
