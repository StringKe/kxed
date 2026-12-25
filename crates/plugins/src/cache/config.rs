use crate::cache::local::{Entry, LocalBackend, LocalCache, LocalExpiry};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// Moka 只接受 1000 个 365 天以内的期限；配置期限与逐 key 的 `MAX_TTL` 都以此为上限。
pub(crate) const MAX_EXPIRATION: Duration = Duration::from_secs(31_536_000_000);
const MAX_CAPACITY_BYTES: u64 = 1_073_741_824;
const MAX_ENTRIES: u64 = 1_048_576;
const MAX_PREFIX_BYTES: usize = 64;
const MAX_REDIS_VALUE_BYTES: u64 = 16_777_216;
const MIN_GENERATION_REFRESH: Duration = Duration::from_millis(100);
const MAX_GENERATION_REFRESH: Duration = Duration::from_secs(60);

/// `cache` 配置段：后端种类、内存容量上限、默认到期时间与 Redis 共享参数。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct CacheConfig {
    pub backend: CacheBackendKind,
    pub max_capacity_bytes: u64,
    pub max_entries: u64,
    #[serde(with = "kxed_duration")]
    pub time_to_live: Option<Duration>,
    #[serde(with = "kxed_duration")]
    pub time_to_idle: Option<Duration>,
    pub redis: CacheRedisConfig,
}

/// `memory`（缺省）是进程内 Moka；`redis`（别名 `valkey`）要求 `RedisPlugin` 提供连接池（`redis.url` 非空）；`database`（别名 `sql`）要求 `SeaOrmPlugin` 提供 SQL 连接，缺时预检与启动同样失败。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CacheBackendKind {
    Memory,
    #[serde(alias = "valkey")]
    Redis,
    #[serde(alias = "sql")]
    Database,
}

/// 只被 Redis 后端读取；容量由 Redis 的 `maxmemory` 承担，`max_capacity_bytes` 与 `max_entries` 只约束 Moka。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct CacheRedisConfig {
    pub prefix: String,
    pub max_value_bytes: u64,
    /// 本进程 generation 缓存时长；到期后的缓存操作重新查询，传播还包含查询耗时。
    #[serde(with = "kxed_duration")]
    pub generation_refresh_interval: Duration,
}

kxed_core::config_section!(
    CacheConfig,
    owners = [crate::cache::CachePlugin],
    cluster_consistent = ["redis.prefix"]
);

impl ConfigSection for CacheConfig {
    const NAMESPACE: &'static str = "cache";

    fn defaults() -> Value {
        json!({
            "backend": "memory",
            "max_capacity_bytes": 67_108_864,
            "max_entries": 65_536,
            "time_to_live": "5m",
            "time_to_idle": null,
            "redis": {
                "prefix": "default",
                "max_value_bytes": 1_048_576,
                "generation_refresh_interval": "1s"
            }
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
        validate_optional("time_to_idle", self.time_to_idle)?;
        self.redis.validate()
    }
}

impl CacheRedisConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        let prefix = &self.prefix;
        if prefix.is_empty()
            || prefix.len() > MAX_PREFIX_BYTES
            || !prefix
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b':')
        {
            return Err(ConfigError::Section {
                namespace: CacheConfig::NAMESPACE,
                message: format!(
                    "redis.prefix must be 1 to {MAX_PREFIX_BYTES} printable ASCII bytes without ':' or whitespace"
                ),
            });
        }
        ConfigError::ensure_range(
            CacheConfig::NAMESPACE,
            "redis.max_value_bytes",
            self.max_value_bytes,
            1,
            MAX_REDIS_VALUE_BYTES,
        )?;
        ConfigError::ensure_duration_range(
            CacheConfig::NAMESPACE,
            "redis.generation_refresh_interval",
            self.generation_refresh_interval,
            MIN_GENERATION_REFRESH,
            MAX_GENERATION_REFRESH,
        )
    }
}

impl CacheConfig {
    /// 期限全部经 [`LocalExpiry`] 计算，不设 Moka 的全局 TTL：全局 TTL 会截短 `insert_with_ttl` 给出的更长期限。
    pub(crate) fn local_backend(&self) -> LocalBackend {
        let minimum_weight = self.max_capacity_bytes.div_ceil(self.max_entries) as u32;
        let cache = LocalCache::builder()
            .max_capacity(self.max_capacity_bytes)
            .weigher(move |key, entry: &Entry| {
                let payload = u32::try_from(key.len().saturating_add(entry.payload_len()))
                    .unwrap_or(u32::MAX);
                payload.max(minimum_weight)
            })
            .expire_after(LocalExpiry {
                idle: self.time_to_idle,
            })
            .build();
        LocalBackend::new(Arc::new(cache), self.max_capacity_bytes, self.time_to_live)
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
