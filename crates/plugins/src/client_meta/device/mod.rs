mod cache;
mod client_hints;
mod ctx;
mod detector;
mod error;
mod matcher;
pub(crate) mod metrics;
mod model;
pub(crate) mod rules;

pub use client_hints::{BrandVersion, ClientHints};
pub use ctx::AppCtxDevice;
pub use detector::DeviceDetector;
pub use error::DeviceError;
pub use model::{DeviceInfo, DeviceKind};
pub use rules::{
    AppRuleSpec, BotRuleSpec, BrandGroupSpec, BrandModelSpec, BrowserRuleSpec, DeviceRuleSpec,
    OsRuleSpec, RuleReloadSummary, RuleSnapshot, MAX_REGEX_PATTERN_BYTES, MAX_TOTAL_RULES,
};
