pub(crate) mod cookie;
mod expiry;
#[cfg(test)]
mod key_tests;

pub use cookie::{CookieProtection, SameSiteConfig, SessionCookieConfig};
pub use expiry::SessionExpiry;

use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// humantime 的 `1y`，错误文案里按 `1year` 显示。
const MAX_SESSION_LIFETIME: Duration = Duration::from_secs(31_557_600);
const MAX_SESSION_RECORD_BYTES: usize = 1_048_576;
const MAX_MEMORY_CAPACITY: u64 = 1_000_000;
const MAX_MEMORY_PAYLOAD_BYTES: u64 = 268_435_456;
pub(crate) const DEFAULT_MAX_RECORD_BYTES: usize = 16_384;
pub(crate) const DEFAULT_ANONYMOUS_TTL: Duration = Duration::from_secs(3_600);
pub(crate) const DEFAULT_BACKEND_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BACKEND_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
pub struct SessionConfig {
    /// 只有 `new()` 按此项选后端；`sql` 与 `backend` 自带 store，写了任何值（含 `memory`）都启动失败。
    pub backend: SessionBackendKind,
    pub cookie: SessionCookieConfig,
    pub expiry: SessionExpiry,
    pub max_record_bytes: usize,
    /// 每次 backend 调用的上限；卡住的自定义 backend 否则会让请求无限期挂起。
    #[serde(with = "humantime_serde")]
    pub backend_timeout: Duration,
    pub memory: SessionMemoryConfig,
    pub anonymous: SessionAnonymousConfig,
    pub always_save: bool,
}

/// `memory`（缺省）只在本进程内；`redis` 要求 `RedisPlugin` 提供连接池（`redis.url` 非空）；
/// `database` 存进 `SeaOrmPlugin` 连接的库，经 facade 需开 `session` 加任一 `seaorm-*` feature。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionBackendKind {
    Memory,
    Redis,
    Database,
}

/// 两个容量各自约束 memory backend 的一个池：匿名请求只能挤占匿名池。
#[derive(Clone, Copy, Deserialize)]
pub struct SessionMemoryConfig {
    pub max_capacity: u64,
    pub anonymous_max_capacity: u64,
}

/// 未带登录标记的 record 在任何 backend 中的存活上限，取它与 `session.expiry` 的较早者。
#[derive(Clone, Copy, Deserialize)]
pub struct SessionAnonymousConfig {
    #[serde(with = "humantime_serde")]
    pub ttl: Duration,
}

kxed_core::config_section!(
    SessionConfig,
    plugins = [crate::SessionPlugin],
    cluster_consistent = [
        "cookie.name",
        "cookie.protection.mode",
        "cookie.protection.key_base64",
        "cookie.protection.previous_keys_base64"
    ],
    secret_keys = [
        "cookie.protection.key_base64",
        "cookie.protection.previous_keys_base64"
    ]
);

impl ConfigSection for SessionConfig {
    const NAMESPACE: &'static str = "session";

    fn defaults() -> Value {
        json!({
            "backend": "memory",
            "cookie": {
                "name": "id",
                "domain": null,
                "path": "/",
                "same_site": "strict",
                "secure": true,
                "http_only": true,
                "protection": { "mode": "plaintext" }
            },
            "expiry": { "kind": "on_inactivity", "duration": "24h" },
            "max_record_bytes": DEFAULT_MAX_RECORD_BYTES,
            "backend_timeout": humantime(DEFAULT_BACKEND_TIMEOUT),
            "memory": { "max_capacity": 12_288, "anonymous_max_capacity": 4_096 },
            "anonymous": { "ttl": humantime(DEFAULT_ANONYMOUS_TTL) },
            "always_save": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.cookie.validate()?;
        self.expiry.validate()?;
        if !(1..=MAX_MEMORY_CAPACITY).contains(&self.memory.max_capacity) {
            return Err(section_error(
                "memory.max_capacity must be between 1 and 1000000",
            ));
        }
        if !(1..=MAX_MEMORY_CAPACITY).contains(&self.memory.anonymous_max_capacity) {
            return Err(section_error(
                "memory.anonymous_max_capacity must be between 1 and 1000000",
            ));
        }
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "anonymous.ttl",
            self.anonymous.ttl,
            Duration::from_secs(1),
            MAX_SESSION_LIFETIME,
        )?;
        if !(256..=MAX_SESSION_RECORD_BYTES).contains(&self.max_record_bytes) {
            return Err(section_error(
                "max_record_bytes must be between 256 and 1048576",
            ));
        }
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "backend_timeout",
            self.backend_timeout,
            Duration::from_millis(1),
            MAX_BACKEND_TIMEOUT,
        )
    }
}

impl SessionConfig {
    /// 只约束选中进程内 memory store 的配置，Redis 与应用自带的 store 不读 `memory.*`；默认值恰好用满预算。
    pub(crate) fn validate_memory_budget(&self) -> Result<(), ConfigError> {
        let records = self.memory.max_capacity + self.memory.anonymous_max_capacity;
        let payload_budget = records
            .checked_mul(self.max_record_bytes as u64)
            .ok_or_else(|| section_error("memory session payload budget overflows"))?;
        if payload_budget > MAX_MEMORY_PAYLOAD_BYTES {
            return Err(section_error(format!(
                "memory.max_capacity plus memory.anonymous_max_capacity times session.max_record_bytes exceeds the 256 MiB payload budget: ({} + {}) * {} = {payload_budget} bytes, the limit is {MAX_MEMORY_PAYLOAD_BYTES}; lower one of the three",
                self.memory.max_capacity,
                self.memory.anonymous_max_capacity,
                self.max_record_bytes
            )));
        }
        Ok(())
    }

    pub(crate) fn record_limits(&self) -> crate::store::RecordLimits {
        crate::store::RecordLimits {
            max_record_bytes: self.max_record_bytes,
            anonymous_ttl: lifetime(self.anonymous.ttl),
            backend_timeout: self.backend_timeout,
        }
    }
}

fn humantime(duration: Duration) -> String {
    humantime_serde::re::humantime::format_duration(duration).to_string()
}

/// 取值已被 `MAX_SESSION_LIFETIME` 封顶，转换不会溢出。
pub(crate) fn lifetime(duration: Duration) -> time::Duration {
    time::Duration::try_from(duration).unwrap_or(time::Duration::MAX)
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: SessionConfig::NAMESPACE,
        message: message.into(),
    }
}
