//! 退休 session 的清理上界。这个值必须小于进程 shutdown deadline，否则关停
//! 会被一条已经无人等待的 session 拖到超时；把它硬编码成 3 秒，deadline 调小
//! 时它超出，测试 harness 想把关停压到几百毫秒时它压不下去。

use super::ConfigError;
use std::time::Duration;

const DEFAULT_MS: u64 = 3_000;
const MIN_MS: u64 = 100;
const MAX_MS: u64 = 60_000;

const FIELD: &str = "fabric.session.retire_deadline_ms";

/// fail-closed：越界或解析失败一律拒绝启动，错误只报字段路径，不回显输入。
pub(super) fn retire_deadline(value: Option<&str>) -> Result<Duration, ConfigError> {
    let millis = match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => DEFAULT_MS,
        Some(value) => value
            .parse::<u64>()
            .map_err(|_| ConfigError::Invalid(FIELD.into()))?,
    };
    let parsed = Duration::from_millis(millis);
    validate_retire_deadline(parsed)?;
    Ok(parsed)
}

/// direct 构造的 `FabricConfig` 没经过任何解析器，`boot` 用同一段判据复核。
pub(super) fn validate_retire_deadline(deadline: Duration) -> Result<(), ConfigError> {
    let millis = deadline.as_millis();
    if (u128::from(MIN_MS)..=u128::from(MAX_MS)).contains(&millis) {
        Ok(())
    } else {
        Err(ConfigError::Invalid(FIELD.into()))
    }
}
