//! `client_meta.*`：统一请求画像配置段，按子特性组合 IP 地理库（`client_meta.ip.*`）与设备识别（`client_meta.device.*`）。

#[cfg(feature = "client-meta-device")]
mod device;
#[cfg(feature = "client-meta-ip")]
mod ip;

#[cfg(feature = "client-meta-device")]
pub use device::{DeviceConfig, DeviceUpdateConfig};
#[cfg(feature = "client-meta-ip")]
pub use ip::{IpConfig, IpUpdateConfig};

use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// 默认单条 User-Agent 最大解析字节数（防超长 Header 拖垮 CPU）。
pub const DEFAULT_MAX_UA_BYTES: usize = 1_024;
/// 允许配置的最小 UA 截断上限。
pub const MIN_MAX_UA_BYTES: usize = 64;
/// 允许配置的最大 UA 截断上限。
pub const MAX_MAX_UA_BYTES: usize = 16_384;
/// 默认 LRU 解析结果缓存容量。
pub const DEFAULT_CACHE_CAPACITY: usize = 16_384;
/// 允许配置的最大 LRU 缓存容量。
pub const MAX_CACHE_CAPACITY: usize = 1_000_000;
/// 默认单份外部规则快照字节上限（16 MiB）。
pub const DEFAULT_MAX_RULES_BYTES: usize = 16 * 1024 * 1024;
/// 允许配置的最小规则快照字节上限（1 KiB）。
pub const MIN_MAX_RULES_BYTES: usize = 1_024;
/// 默认后台规则热更新轮询间隔（24 小时）。
pub const DEFAULT_UPDATE_INTERVAL: Duration = Duration::from_secs(86_400);
/// 默认后台拉取外部规则快照的请求超时（30 秒）。
pub const DEFAULT_UPDATE_TIMEOUT: Duration = Duration::from_secs(30);

const MIN_UPDATE_INTERVAL: Duration = Duration::from_millis(10);
const MAX_UPDATE_INTERVAL: Duration = Duration::from_secs(365 * 86_400);

/// `client_meta` 统一配置段。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ClientMetaConfig {
    /// IP 地理与 ASN 查询子配置（`client-meta-ip` 特性启用）。
    #[cfg(feature = "client-meta-ip")]
    #[serde(default)]
    pub ip: IpConfig,
    /// User-Agent 与 Client Hints 设备识别子配置（`client-meta-device` 特性启用）。
    #[cfg(feature = "client-meta-device")]
    #[serde(default)]
    pub device: DeviceConfig,
}

#[cfg(all(feature = "client-meta-ip", feature = "client-meta-device"))]
kxed_core::config_section!(
    ClientMetaConfig,
    owners = [crate::client_meta::ClientMetaPlugin],
    secret_keys = ["ip.update.url", "device.update.url"]
);

#[cfg(all(feature = "client-meta-ip", not(feature = "client-meta-device")))]
kxed_core::config_section!(
    ClientMetaConfig,
    owners = [crate::client_meta::ClientMetaPlugin],
    secret_keys = ["ip.update.url"]
);

#[cfg(all(not(feature = "client-meta-ip"), feature = "client-meta-device"))]
kxed_core::config_section!(
    ClientMetaConfig,
    owners = [crate::client_meta::ClientMetaPlugin],
    secret_keys = ["device.update.url"]
);

impl ConfigSection for ClientMetaConfig {
    const NAMESPACE: &'static str = "client_meta";

    fn defaults() -> Value {
        let mut map = serde_json::Map::new();
        #[cfg(feature = "client-meta-ip")]
        map.insert(
            "ip".to_owned(),
            json!({
                "database": "",
                "update": {
                    "url": "",
                    "interval": "24h",
                },
            }),
        );
        #[cfg(feature = "client-meta-device")]
        map.insert(
            "device".to_owned(),
            json!({
                "rules_path": Value::Null,
                "max_ua_bytes": DEFAULT_MAX_UA_BYTES,
                "cache_capacity": DEFAULT_CACHE_CAPACITY,
                "builtin_fallback": true,
                "update": {
                    "url": "",
                    "interval": "24h",
                    "timeout": "30s",
                    "sha256": Value::Null,
                    "max_rules_bytes": DEFAULT_MAX_RULES_BYTES,
                },
            }),
        );
        Value::Object(map)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        #[cfg(feature = "client-meta-ip")]
        self.ip.validate(Self::NAMESPACE)?;
        #[cfg(feature = "client-meta-device")]
        self.device.validate(Self::NAMESPACE)?;
        Ok(())
    }
}

fn default_update_interval() -> Duration {
    DEFAULT_UPDATE_INTERVAL
}
