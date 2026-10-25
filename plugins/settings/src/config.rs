//! `settings.*`：设置表的重读间隔。各组的字段与缺省值写在代码里（`#[derive(SettingsGroup)]`）。

use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SettingsConfig {
    /// 服务进程重读 `kxed_settings` 的间隔，也是别的进程保存的值在本进程生效的最长延迟。
    #[serde(with = "humantime_serde")]
    pub refresh_interval: Duration,
}

kxed_core::config_section!(SettingsConfig, owners = [crate::SettingsPlugin]);

impl ConfigSection for SettingsConfig {
    const NAMESPACE: &'static str = "settings";

    fn defaults() -> Value {
        json!({
            "refresh_interval": "5s",
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "refresh_interval",
            self.refresh_interval,
            Duration::from_millis(10),
            Duration::from_secs(600),
        )
    }
}

/// 与 `ConfigSection::defaults` 同一组取值。
impl Default for SettingsConfig {
    fn default() -> Self {
        Self {
            refresh_interval: Duration::from_secs(5),
        }
    }
}
