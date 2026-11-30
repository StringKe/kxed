//! User-Agent 与 `Sec-CH-UA*` Client Hints 设备、操作系统、浏览器、国产手机品牌、App WebView 与爬虫识别及原子热更新插件。
//!
//! ```
//! use axum::http::HeaderMap;
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::device::{AppCtxDevice, DeviceInfo};
//!
//! async fn inspect(ctx: AppCtx, headers: HeaderMap) -> Result<String, AppErr> {
//!     let info = ctx.detect_headers(&headers)?;
//!     Ok(info.browser_name.unwrap_or_else(|| "unknown".to_owned()))
//! }
//!
//! async fn extracted(info: DeviceInfo) -> &'static str {
//!     info.device_type.as_str()
//! }
//! ```

mod cache;
mod client_hints;
mod config;
mod ctx;
mod detector;
mod error;
mod matcher;
mod metrics;
mod model;
mod plugin;
mod rules;
#[cfg(feature = "device-update")]
mod update;

pub use client_hints::{BrandVersion, ClientHints};
pub use config::{
    DeviceConfig, DeviceUpdateConfig, DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_RULES_BYTES,
    DEFAULT_MAX_UA_BYTES, DEFAULT_UPDATE_INTERVAL, DEFAULT_UPDATE_TIMEOUT, MAX_CACHE_CAPACITY,
    MAX_MAX_UA_BYTES, MIN_MAX_RULES_BYTES, MIN_MAX_UA_BYTES,
};
pub use ctx::AppCtxDevice;
pub use detector::DeviceDetector;
pub use error::DeviceError;
pub use model::{DeviceInfo, DeviceKind};
pub use plugin::{DeviceCapability, DevicePlugin};
pub use rules::{
    AppRuleSpec, BotRuleSpec, BrandGroupSpec, BrandModelSpec, BrowserRuleSpec, DeviceRuleSpec,
    OsRuleSpec, RuleReloadSummary, RuleSnapshot, MAX_REGEX_PATTERN_BYTES, MAX_TOTAL_RULES,
};

#[cfg(doctest)]
mod readme_examples {}
