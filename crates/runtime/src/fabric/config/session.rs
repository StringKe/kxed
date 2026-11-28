//! 被替换 session 在运行期 drain 的上界，到期强制回收，漏唤醒不会变成永久泄漏。
//! 关停不受它约束：shutdown 直接 abort 退休 session 的清理 task，按 Fabric deadline 回收。

use super::detector::scalar;
use super::FabricConfigError;
use std::time::Duration;

const DEFAULT: Duration = Duration::from_secs(3);
const MIN: Duration = Duration::from_millis(100);
const MAX: Duration = Duration::from_secs(60);

const FIELD: &str = "fabric.session.retire_timeout";

/// fail-closed：越界或解析失败一律拒绝启动，错误只报字段路径，不回显输入。
pub(super) fn retire_timeout(value: Option<&str>) -> Result<Duration, FabricConfigError> {
    let parsed = scalar(value, FIELD, DEFAULT, kxed_duration::parse_duration)?;
    validate_retire_timeout(parsed)?;
    Ok(parsed)
}

/// direct 构造的 `FabricSettings` 没经过任何解析器，`boot` 用同一段判据复核。
pub(super) fn validate_retire_timeout(timeout: Duration) -> Result<(), FabricConfigError> {
    if (MIN..=MAX).contains(&timeout) {
        Ok(())
    } else {
        Err(FabricConfigError::Invalid(FIELD.into()))
    }
}
