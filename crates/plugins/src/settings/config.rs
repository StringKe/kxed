//! `settings.*`：配置组表（`kxed_settings`）与特性开关覆盖表（`kxed_features`）共用的重读间隔。
//! 各配置组的字段与缺省值写在代码里（`#[derive(SettingsGroup)]`），特性开关与缺省放量经 `SettingsPlugin::with_feature` 声明。

use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SettingsConfig {
    /// 重读之间的等待间隔；查询与串行等待另计，故障期间不保证传播时限。
    #[serde(with = "kxed_duration")]
    pub refresh_interval: Duration,
}

kxed_core::config_section!(SettingsConfig, owners = [crate::settings::SettingsPlugin]);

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
