use crate::auth::otp::format::{MAX_CODE_LEN, MIN_CODE_LEN};
use crate::auth::otp::OtpPlugin;
use kxed_core::ConfigSection;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const MIN_KEY_PREFIX_BYTES: usize = 1;
const MAX_KEY_PREFIX_BYTES: usize = 128;
const MIN_CONFIG_TTL: Duration = Duration::from_secs(1);
pub(crate) const MIN_ISSUE_TTL: Duration = Duration::from_millis(1);
pub(crate) const MAX_OTP_TTL: Duration = Duration::from_secs(86_400);
pub(crate) const MIN_MAX_ATTEMPTS: u32 = 1;
pub(crate) const MAX_MAX_ATTEMPTS: u32 = 100;

/// `[otp]` 强类型配置段，声明缓存键前缀、默认有效期、冷却时间、尝试上限与验证码默认位数。
#[non_exhaustive]
#[derive(Clone, Debug, Serialize, Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(
    namespace = "otp",
    owners = [OtpPlugin],
    cluster_consistent = ["key_prefix"],
    check = check_config
)]
pub struct OtpConfig {
    /// 共享缓存键名前缀，用于隔离 OTP 命名空间（默认 `"kxed:otp"`）。
    #[config(default = "kxed:otp".to_owned())]
    pub key_prefix: String,
    /// 默认验证码有效期（默认 `5m`，允许范围 `1s..=24h`）。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(300))]
    pub default_lifetime: Duration,
    /// 默认同目标重发冷却时长（默认 `60s`，设为 `0s` 关闭默认冷却，允许范围 `0s..=24h`）。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(60))]
    pub default_cooldown: Duration,
    /// 默认单条验证码允许的最大失败尝试次数（默认 `5`，允许范围 `1..=100`）。
    #[config(default = 5)]
    pub default_max_attempts: u32,
    /// 默认纯数字验证码位数（默认 `6`，允许范围 `MIN_CODE_LEN..=MAX_CODE_LEN`）。
    #[config(default = 6)]
    pub default_code_len: usize,
}

impl Default for OtpConfig {
    fn default() -> Self {
        Self {
            key_prefix: "kxed:otp".to_owned(),
            default_lifetime: Duration::from_secs(300),
            default_cooldown: Duration::from_secs(60),
            default_max_attempts: 5,
            default_code_len: 6,
        }
    }
}

fn check_config(config: &OtpConfig) -> Result<(), String> {
    let prefix = &config.key_prefix;
    if !(MIN_KEY_PREFIX_BYTES..=MAX_KEY_PREFIX_BYTES).contains(&prefix.len())
        || !prefix.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(format!(
            "key_prefix must be {MIN_KEY_PREFIX_BYTES}..={MAX_KEY_PREFIX_BYTES} visible ASCII bytes without whitespace"
        ));
    }
    if !(MIN_CONFIG_TTL..=MAX_OTP_TTL).contains(&config.default_lifetime) {
        return Err("default_lifetime must be between 1s and 24h".to_owned());
    }
    if config.default_cooldown > MAX_OTP_TTL {
        return Err("default_cooldown must not exceed 24h".to_owned());
    }
    if !(MIN_MAX_ATTEMPTS..=MAX_MAX_ATTEMPTS).contains(&config.default_max_attempts) {
        return Err(format!(
            "default_max_attempts must be between {MIN_MAX_ATTEMPTS} and {MAX_MAX_ATTEMPTS}"
        ));
    }
    if !(MIN_CODE_LEN..=MAX_CODE_LEN).contains(&config.default_code_len) {
        return Err(format!(
            "default_code_len must be between {MIN_CODE_LEN} and {MAX_CODE_LEN}"
        ));
    }
    Ok(())
}
