//! `features.*`：覆盖表的重读间隔。开关本身与缺省放量写在代码里（`FeaturesPlugin::with_feature`）。

use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FeaturesConfig {
    /// 服务进程重读 `kxed_features` 的间隔，也是别的进程写下的覆盖在本进程生效的最长延迟。
    #[serde(with = "humantime_serde")]
    pub refresh_interval: Duration,
}

kxed_core::config_section!(FeaturesConfig, owners = [crate::FeaturesPlugin]);

impl ConfigSection for FeaturesConfig {
    const NAMESPACE: &'static str = "features";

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
impl Default for FeaturesConfig {
    fn default() -> Self {
        Self {
            refresh_interval: Duration::from_secs(5),
        }
    }
}
