mod cookie;
mod expiry;

pub use cookie::{CookieProtection, SameSiteConfig, SessionCookieConfig};
pub use expiry::SessionExpiry;

use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_SESSION_LIFETIME_SECS: u64 = 31_536_000;
const MAX_SESSION_RECORD_BYTES: usize = 1_048_576;
const MAX_MEMORY_CAPACITY: u64 = 1_000_000;
#[cfg(feature = "memory-store")]
const MAX_MEMORY_PAYLOAD_BYTES: u64 = 268_435_456;
pub(crate) const DEFAULT_MAX_RECORD_BYTES: usize = 16_384;
pub(crate) const DEFAULT_ANONYMOUS_TTL_SECS: u64 = 3_600;
pub(crate) const DEFAULT_BACKEND_TIMEOUT_MS: u64 = 5_000;
const MAX_BACKEND_TIMEOUT_MS: u64 = 300_000;

#[derive(Deserialize)]
pub struct SessionConfig {
    pub cookie: SessionCookieConfig,
    pub expiry: SessionExpiry,
    pub max_record_bytes: usize,
    /// 每次 backend 调用的上限；卡住的自定义 backend 否则会让请求无限期挂起。
    pub backend_timeout_ms: u64,
    pub memory: SessionMemoryConfig,
    pub anonymous: SessionAnonymousConfig,
    pub always_save: bool,
    pub allow_process_local_in_cluster: bool,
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
    pub ttl_seconds: u64,
}

impl ConfigSection for SessionConfig {
    const NAMESPACE: &'static str = "session";

    fn defaults() -> Value {
        json!({
            "cookie": {
                "name": "id",
                "domain": null,
                "path": "/",
                "same_site": "strict",
                "secure": true,
                "http_only": true,
                "protection": { "mode": "plaintext" }
            },
            "expiry": { "kind": "on_inactivity", "seconds": 86_400 },
            "max_record_bytes": DEFAULT_MAX_RECORD_BYTES,
            "backend_timeout_ms": DEFAULT_BACKEND_TIMEOUT_MS,
            "memory": { "max_capacity": 12_288, "anonymous_max_capacity": 4_096 },
            "anonymous": { "ttl_seconds": DEFAULT_ANONYMOUS_TTL_SECS },
            "always_save": false,
            "allow_process_local_in_cluster": false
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
        if !(1..=MAX_SESSION_LIFETIME_SECS).contains(&self.anonymous.ttl_seconds) {
            return Err(section_error(
                "anonymous.ttl_seconds must be between 1 and 31536000",
            ));
        }
        if !(256..=MAX_SESSION_RECORD_BYTES).contains(&self.max_record_bytes) {
            return Err(section_error(
                "max_record_bytes must be between 256 and 1048576",
            ));
        }
        if !(1..=MAX_BACKEND_TIMEOUT_MS).contains(&self.backend_timeout_ms) {
            return Err(section_error(
                "backend_timeout_ms must be between 1 and 300000",
            ));
        }
        Ok(())
    }
}

impl SessionConfig {
    #[cfg(feature = "memory-store")]
    pub(crate) fn validate_memory_budget(&self) -> Result<(), ConfigError> {
        let payload_budget = (self.memory.max_capacity + self.memory.anonymous_max_capacity)
            .checked_mul(self.max_record_bytes as u64)
            .ok_or_else(|| section_error("memory session payload budget overflows"))?;
        if payload_budget > MAX_MEMORY_PAYLOAD_BYTES {
            return Err(section_error(
                "memory.max_capacity plus memory.anonymous_max_capacity times session.max_record_bytes exceeds the 256 MiB payload budget",
            ));
        }
        Ok(())
    }

    pub(crate) fn record_limits(&self) -> crate::store::RecordLimits {
        crate::store::RecordLimits {
            max_record_bytes: self.max_record_bytes,
            anonymous_ttl: time::Duration::seconds(self.anonymous.ttl_seconds as i64),
            backend_timeout: std::time::Duration::from_millis(self.backend_timeout_ms),
        }
    }
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: SessionConfig::NAMESPACE,
        message: message.into(),
    }
}
