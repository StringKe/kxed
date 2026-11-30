//! `otp` 官方插件再导出。

pub use kxed_plugins::otp::{
    AppCtxOtp, CacheOtpStore, IssuedOtp, OtpCapability, OtpConfig, OtpError, OtpFormat,
    OtpIssueOptions, OtpMetrics, OtpPlugin, OtpRecord, OtpService, OtpStatus, OtpStore,
    OtpStoreDecision, OtpStoreFuture, OtpStoreMutation, OtpVerification,
    ALPHANUMERIC_UPPER_ALPHABET, MAX_CODE_LEN, MAX_METADATA_BYTES, MAX_PURPOSE_BYTES,
    MAX_TARGET_BYTES, MAX_TOKEN_BYTES, MIN_CODE_LEN, MIN_TOKEN_BYTES,
};
