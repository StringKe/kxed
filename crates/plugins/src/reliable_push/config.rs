//! `reliable_push.*`：可靠推送的后端、保留条数、过期时间与 Redis 键前缀。

use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// 单 topic 保留条数上限，防配置过大耗尽进程、数据库或 Redis 内存。
pub const MAX_RETENTION: usize = 100_000;

/// 可靠推送后端类型：`memory`（默认）只在本进程有效；`redis`（别名 `valkey`）复用 `RedisPlugin`；`database`（别名 `sql`）复用 `SeaOrmPlugin`。
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReliablePushBackendKind {
    #[default]
    Memory,
    #[serde(alias = "valkey")]
    Redis,
    #[serde(alias = "sql")]
    Database,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ReliablePushConfig {
    /// `memory` 只在本进程有效；`redis`（别名 `valkey`）与 `database`（别名 `sql`）支持跨进程与重启后补发。
    pub backend: ReliablePushBackendKind,
    /// 每个 topic 保留的事件条数，超出后更早的序号不可补发。
    pub retention: usize,
    /// 事件保留时长（默认 `"24h"`），超过该时长的日志条不再参与补发。
    #[serde(with = "kxed_duration")]
    pub ttl: Duration,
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
            "ttl": "24h",
            "key_prefix": "kxed:push:",
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        match self.backend {
            ReliablePushBackendKind::Memory => {}
            ReliablePushBackendKind::Redis => {
                #[cfg(not(feature = "reliable-push-redis"))]
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    "backend = redis needs the kxed feature `reliable-push-redis` or `cluster-backends` (kxed-plugins feature `reliable-push-redis`)",
                ));
            }
            ReliablePushBackendKind::Database => {
                #[cfg(not(feature = "reliable-push-sql"))]
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    "backend = database needs the kxed feature `reliable-push-sql` (kxed-plugins feature `reliable-push-sql`)",
                ));
            }
        }
        if !(1..=MAX_RETENTION).contains(&self.retention) {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                format!("retention must be between 1 and {MAX_RETENTION}"),
            ));
        }
        if self.ttl.is_zero() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "ttl must be greater than 0",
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
    use super::{MAX_RETENTION, ReliablePushBackendKind, ReliablePushConfig};
    use kxed_core::ConfigLoader;
    use std::time::Duration;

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

    fn load_ttl(ttl: &str) -> Result<Duration, String> {
        ConfigLoader::testing()
            .with_override("reliable_push.ttl", ttl)
            .unwrap()
            .load()
            .unwrap()
            .config::<ReliablePushConfig>()
            .map(|config| config.ttl)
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
    fn ttl_defaults_to_24h_and_rejects_zero() {
        let default_cfg = ConfigLoader::testing()
            .load()
            .unwrap()
            .config::<ReliablePushConfig>()
            .unwrap();
        assert_eq!(default_cfg.ttl, Duration::from_secs(86_400));
        assert_eq!(load_ttl("5m").unwrap(), Duration::from_secs(300));
        assert_eq!(load_ttl("250ms").unwrap(), Duration::from_millis(250));
        assert!(load_ttl("0s").is_err());
    }

    #[test]
    fn backend_accepts_valkey_and_sql_aliases() {
        let valkey = ConfigLoader::testing()
            .with_override("reliable_push.backend", "valkey")
            .unwrap()
            .load()
            .unwrap()
            .config::<ReliablePushConfig>();
        #[cfg(feature = "reliable-push-redis")]
        assert_eq!(valkey.unwrap().backend, ReliablePushBackendKind::Redis);
        #[cfg(not(feature = "reliable-push-redis"))]
        assert!(
            valkey
                .err()
                .unwrap()
                .to_string()
                .contains("reliable-push-redis")
        );

        for alias in ["database", "sql"] {
            let db = ConfigLoader::testing()
                .with_override("reliable_push.backend", alias)
                .unwrap()
                .load()
                .unwrap()
                .config::<ReliablePushConfig>();
            #[cfg(feature = "reliable-push-sql")]
            assert_eq!(db.unwrap().backend, ReliablePushBackendKind::Database);
            #[cfg(not(feature = "reliable-push-sql"))]
            assert!(db.err().unwrap().to_string().contains("reliable-push-sql"));
        }
    }
}
