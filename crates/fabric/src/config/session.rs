//! 被替换 session 在运行期 drain 的上界，到期强制回收，漏唤醒不会变成永久泄漏。
//! 关停不受它约束：shutdown 直接 abort 退休 session 的清理 task，按 Fabric deadline 回收。

use super::detector::scalar;
use super::ConfigError;
use std::time::Duration;

const DEFAULT: Duration = Duration::from_secs(3);
const MIN: Duration = Duration::from_millis(100);
const MAX: Duration = Duration::from_secs(60);

const FIELD: &str = "fabric.session.retire_deadline";

/// fail-closed：越界或解析失败一律拒绝启动，错误只报字段路径，不回显输入。
pub(super) fn retire_deadline(value: Option<&str>) -> Result<Duration, ConfigError> {
    let parsed = scalar(value, FIELD, DEFAULT, humantime::parse_duration)?;
    validate_retire_deadline(parsed)?;
    Ok(parsed)
}

/// direct 构造的 `FabricConfig` 没经过任何解析器，`boot` 用同一段判据复核。
pub(super) fn validate_retire_deadline(deadline: Duration) -> Result<(), ConfigError> {
    if (MIN..=MAX).contains(&deadline) {
        Ok(())
    } else {
        Err(ConfigError::Invalid(FIELD.into()))
    }
}
