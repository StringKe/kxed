pub(crate) mod cookie;
mod expiry;
#[cfg(test)]
mod tests;

pub use cookie::{CookieProtection, SameSiteConfig, SessionCookieConfig};
pub use expiry::SessionExpiry;

use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_SESSION_LIFETIME: Duration = Duration::from_secs(31_557_600);
const MAX_SESSION_RECORD_BYTES: usize = 1_048_576;
const MAX_MEMORY_ENTRIES: u64 = 1_000_000;
const MAX_MEMORY_PAYLOAD_BYTES: u64 = 268_435_456;
pub(crate) const DEFAULT_MAX_RECORD_BYTES: usize = 16_384;
pub(crate) const DEFAULT_COOKIE_MAX_RECORD_BYTES: usize = 2_048;
pub(crate) const MAX_COOKIE_RECORD_BYTES: usize = 2_800;
pub(crate) const DEFAULT_ANONYMOUS_TTL: Duration = Duration::from_secs(3_600);
pub(crate) const DEFAULT_BACKEND_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BACKEND_TIMEOUT: Duration = Duration::from_secs(300);

/// `session` 配置段，控制会话后端、Cookie 属性、过期策略、单条记录体积与内存预算。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct SessionConfig {
    /// 会话存储后端类型；仅对 [`crate::session::SessionPlugin::new`] 生效。
    pub backend: SessionBackendKind,
    /// 会话 Cookie 名称、作用域与签名/加密保护配置。
    pub cookie: SessionCookieConfig,
    /// 会话默认过期策略。
    pub expiry: SessionExpiry,
    /// 单条会话编码后的最大字节数（`256..=1048576`，默认 `16384`）。
    pub max_record_bytes: usize,
    /// 单次存储后端调用的超时上限（`1ms..=300s`，默认 `5s`）。
    #[serde(with = "kxed_duration")]
    pub backend_timeout: Duration,
    /// 内存后端的已登录池与匿名池容量配置。
    pub memory: SessionMemoryConfig,
    /// 未认证匿名会话的存活策略。
    pub anonymous: SessionAnonymousConfig,
    /// 是否在每次请求结束时无条件写回会话以刷新滑动过期时间。
    pub always_save: bool,
}

/// `session.backend` 可选的内置会话存储后端。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionBackendKind {
    /// 进程内双池 LRU 内存存储（默认）。
    Memory,
    /// 基于 `RedisPlugin` 连接池的共享 Redis / Valkey 存储。
    #[serde(alias = "valkey")]
    Redis,
    /// 基于 `SeaOrmPlugin` 连接的共享或本地 SQL 数据库存储。
    #[serde(alias = "sql")]
    Database,
    /// 无服务端存储的 AEAD 加密客户端 Cookie 会话（受 4 KiB 浏览器限制）。
    Cookie,
}

/// `session.memory` 配置：独立限制已登录池与匿名池的最大条目数，总有效载荷预算不超过 256 MiB。
#[derive(Clone, Copy, Deserialize)]
#[non_exhaustive]
pub struct SessionMemoryConfig {
    /// 已登录会话池最大条目数（`1..=1000000`，默认 `12288`）。
    pub max_entries: u64,
    /// 匿名访客会话池最大条目数（`1..=1000000`，默认 `4096`）。
    pub max_anonymous_entries: u64,
}

/// `session.anonymous` 配置：约束未携带认证标记会话的最大存活时间。
#[derive(Clone, Copy, Deserialize)]
#[non_exhaustive]
pub struct SessionAnonymousConfig {
    /// 匿名会话在后端中的存活上限，实际过期时刻取该值与 `session.expiry` 的较早者。
    #[serde(with = "kxed_duration")]
    pub ttl: Duration,
}

kxed_core::config_section!(
    SessionConfig,
    owners = [crate::session::SessionPlugin],
    cluster_consistent = [
        "cookie.name",
        "cookie.protection.mode",
        "cookie.protection.key",
        "cookie.protection.previous_keys"
    ],
    secret_keys = ["cookie.protection.key", "cookie.protection.previous_keys"]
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
                "partitioned": false,
                "protection": { "mode": "plaintext" }
            },
            "expiry": { "kind": "on_inactivity", "duration": "24h" },
            "max_record_bytes": DEFAULT_MAX_RECORD_BYTES,
            "backend_timeout": duration_text(DEFAULT_BACKEND_TIMEOUT),
            "memory": { "max_entries": 12_288, "max_anonymous_entries": 4_096 },
            "anonymous": { "ttl": duration_text(DEFAULT_ANONYMOUS_TTL) },
            "always_save": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.cookie.validate()?;
        self.expiry.validate()?;
        if !(1..=MAX_MEMORY_ENTRIES).contains(&self.memory.max_entries) {
            return Err(section_error(
                "memory.max_entries must be between 1 and 1000000",
            ));
        }
        if !(1..=MAX_MEMORY_ENTRIES).contains(&self.memory.max_anonymous_entries) {
            return Err(section_error(
                "memory.max_anonymous_entries must be between 1 and 1000000",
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
    pub(crate) fn validate_memory_budget(&self) -> Result<(), ConfigError> {
        let records = self.memory.max_entries + self.memory.max_anonymous_entries;
        let payload_budget = records
            .checked_mul(self.max_record_bytes as u64)
            .ok_or_else(|| section_error("memory session payload budget overflows"))?;
        if payload_budget > MAX_MEMORY_PAYLOAD_BYTES {
            return Err(section_error(format!(
                "memory.max_entries plus memory.max_anonymous_entries times session.max_record_bytes exceeds the 256 MiB payload budget: ({} + {}) * {} = {payload_budget} bytes, the limit is {MAX_MEMORY_PAYLOAD_BYTES}; lower one of the three",
                self.memory.max_entries,
                self.memory.max_anonymous_entries,
                self.max_record_bytes
            )));
        }
        Ok(())
    }

    pub(crate) fn effective_max_record_bytes(
        &self,
        explicit_max_record_bytes: bool,
    ) -> Result<usize, ConfigError> {
        if self.backend != SessionBackendKind::Cookie {
            return Ok(self.max_record_bytes);
        }
        if !explicit_max_record_bytes {
            return Ok(DEFAULT_COOKIE_MAX_RECORD_BYTES);
        }
        if self.max_record_bytes > MAX_COOKIE_RECORD_BYTES {
            return Err(section_error(format!(
                "session.backend = \"cookie\" requires max_record_bytes <= {MAX_COOKIE_RECORD_BYTES} (browsers cap cookies at 4096 bytes)"
            )));
        }
        Ok(self.max_record_bytes)
    }

    pub(crate) fn record_limits(&self) -> crate::session::store::RecordLimits {
        self.record_limits_with_max(self.max_record_bytes)
    }

    pub(crate) fn record_limits_with_max(
        &self,
        max_record_bytes: usize,
    ) -> crate::session::store::RecordLimits {
        crate::session::store::RecordLimits {
            max_record_bytes,
            anonymous_ttl: lifetime(self.anonymous.ttl),
            backend_timeout: self.backend_timeout,
        }
    }
}

fn duration_text(duration: Duration) -> String {
    kxed_duration::format_duration(duration).to_string()
}

pub(crate) fn lifetime(duration: Duration) -> time::Duration {
    time::Duration::try_from(duration).unwrap_or(time::Duration::MAX)
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: SessionConfig::NAMESPACE,
        message: message.into(),
    }
}
