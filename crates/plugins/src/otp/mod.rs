//! 通用一次性验证码与高熵令牌插件。

mod config;
mod ctx;
mod decision;
mod error;
mod format;
mod metrics;
mod options;
mod plugin;
mod service;
mod store;

pub use config::OtpConfig;
pub use ctx::AppCtxOtp;
pub use error::OtpError;
pub use format::{
    OtpFormat, ALPHANUMERIC_UPPER_ALPHABET, MAX_CODE_LEN, MAX_METADATA_BYTES, MAX_PURPOSE_BYTES,
    MAX_TARGET_BYTES, MAX_TOKEN_BYTES, MIN_CODE_LEN, MIN_TOKEN_BYTES,
};
pub use metrics::OtpMetrics;
pub use options::{IssuedOtp, OtpIssueOptions, OtpStatus, OtpVerification};
pub use plugin::{OtpCapability, OtpPlugin};
pub use service::OtpService;
pub use store::{
    CacheOtpStore, OtpRecord, OtpStore, OtpStoreDecision, OtpStoreFuture, OtpStoreMutation,
};

#[cfg(test)]
mod tests;
