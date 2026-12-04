//! `reliable_push.*`：可靠推送的后端、保留条数与 Redis 键前缀。

use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

/// 单 topic 保留条数上限，防配置过大耗尽进程或 Redis 内存。
pub const MAX_RETENTION: usize = 100_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ReliablePushConfig {
    /// `memory` 只在本进程有效；`redis` 跨进程、进程重启后仍可补发。
    pub backend: String,
    /// 每个 topic 保留的事件条数，超出后更早的序号不可补发。
    pub retention: usize,
    /// `redis` 后端的键前缀。
    pub key_prefix: String,
}

kxed_core::config_section!(
    ReliablePushConfig,
    owners = [crate::reliable_push::ReliablePushPlugin]
);

impl ConfigSection for ReliablePushConfig {
    const NAMESPACE: &'static str = "reliable_push";

    fn defaults() -> Value {
        json!({
            "backend": "memory",
            "retention": 1024,
            "key_prefix": "kxed:push:",
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        match self.backend.as_str() {
            "memory" => {}
            "redis" | "valkey" => {
                #[cfg(not(feature = "reliable-push-redis"))]
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    "backend = redis needs the kxed feature `reliable-push-redis` or `cluster-backends` (kxed-plugins feature `reliable-push-redis`)",
                ));
            }
            other => {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    format!("backend must be memory or redis (alias: valkey), not {other}"),
                ));
            }
        }
        if !(1..=MAX_RETENTION).contains(&self.retention) {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                format!("retention must be between 1 and {MAX_RETENTION}"),
            ));
        }
        if self.key_prefix.is_empty() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "key_prefix must not be empty",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{ReliablePushConfig, MAX_RETENTION};
    use kxed_core::ConfigLoader;

    fn load_retention(retention: usize) -> Result<(), String> {
        ConfigLoader::testing()
            .with_override("reliable_push.retention", retention as u64)
            .unwrap()
            .load()
            .unwrap()
            .config::<ReliablePushConfig>()
            .map(drop)
            .map_err(|error| error.to_string())
    }

    #[test]
    fn retention_is_bounded_above_and_below() {
        assert!(load_retention(1).is_ok());
        assert!(load_retention(MAX_RETENTION).is_ok());
        assert!(load_retention(0).is_err());
        assert!(load_retention(MAX_RETENTION + 1).is_err());
    }

    #[test]
    fn backend_accepts_valkey_alias() {
        let result = ConfigLoader::testing()
            .with_override("reliable_push.backend", "valkey")
            .unwrap()
            .load()
            .unwrap()
            .config::<ReliablePushConfig>();
        #[cfg(feature = "reliable-push-redis")]
        assert_eq!(result.unwrap().backend, "valkey");
        #[cfg(not(feature = "reliable-push-redis"))]
        assert!(result
            .err()
            .unwrap()
            .to_string()
            .contains("reliable-push-redis"));
    }
}
