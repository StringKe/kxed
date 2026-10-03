use crate::LocalCache;
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// moka 在 build 时对超过 1000 个 365 天的期限 panic，配置期先拒绝。
const MAX_EXPIRATION: Duration = Duration::from_secs(31_536_000_000);
const MAX_CAPACITY_BYTES: u64 = 1_073_741_824;
const MAX_ENTRIES: u64 = 1_048_576;

#[derive(Clone, Deserialize)]
pub struct CacheConfig {
    pub max_capacity_bytes: u64,
    pub max_entries: u64,
    #[serde(with = "humantime_serde")]
    pub time_to_live: Option<Duration>,
    #[serde(with = "humantime_serde")]
    pub time_to_idle: Option<Duration>,
    pub allow_process_local_in_cluster: bool,
}

impl ConfigSection for CacheConfig {
    const NAMESPACE: &'static str = "cache";

    fn defaults() -> Value {
        json!({
            "max_capacity_bytes": 67_108_864,
            "max_entries": 65_536,
            "time_to_live": "5m",
            "time_to_idle": null,
            "allow_process_local_in_cluster": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_capacity_bytes",
            self.max_capacity_bytes,
            1,
            MAX_CAPACITY_BYTES,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_entries",
            self.max_entries,
            1,
            MAX_ENTRIES,
        )?;
        validate_optional("time_to_live", self.time_to_live)?;
        validate_optional("time_to_idle", self.time_to_idle)
    }
}

impl CacheConfig {
    pub(crate) fn build_cache(&self) -> LocalCache {
        let minimum_weight = self.max_capacity_bytes.div_ceil(self.max_entries) as u32;
        let mut builder = LocalCache::builder()
            .max_capacity(self.max_capacity_bytes)
            .weigher(move |key, value| {
                let payload =
                    u32::try_from(key.len().saturating_add(value.len())).unwrap_or(u32::MAX);
                payload.max(minimum_weight)
            });
        if let Some(duration) = self.time_to_live {
            builder = builder.time_to_live(duration);
        }
        if let Some(duration) = self.time_to_idle {
            builder = builder.time_to_idle(duration);
        }
        builder.build()
    }
}

fn validate_optional(name: &str, value: Option<Duration>) -> Result<(), ConfigError> {
    match value {
        Some(value) => ConfigError::ensure_duration_range(
            CacheConfig::NAMESPACE,
            name,
            value,
            Duration::from_secs(1),
            MAX_EXPIRATION,
        ),
        None => Ok(()),
    }
}
