//! 统一缓存与互斥锁插件：支持进程内有界 Moka 后端、基于 SeaORM 的 SQL 后端与基于 Redis/Valkey 连接池的跨进程共享后端。

mod backend;
mod claim;
mod config;
mod cooldown;
mod ctx;
mod error;
mod handle;
#[cfg(feature = "cache-http")]
mod http;
#[cfg(feature = "cache-http")]
mod idempotency;
mod local;
mod lock;
mod plugin;
#[cfg(feature = "cache-redis")]
mod redis;
mod select;
mod sorted;
#[cfg(feature = "cache-sql")]
mod sql;
mod tables;
mod tags;
mod topology;
mod trace;

use std::sync::Arc;

pub use backend::{CacheBackend, CacheFuture};
pub use config::{CacheBackendKind, CacheConfig, CacheRedisConfig};
pub use cooldown::CooldownDeduper;
pub use ctx::AppCtxCache;
pub use error::CacheError;
pub use handle::{Cache, CacheUsage, MAX_KEY_BYTES, MAX_TTL, WEBHOOK_PROCESSING_TTL};
#[cfg(feature = "cache-http")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache-http")))]
pub use http::{
    response_cache, ResponseCache, ResponseCacheConfig, ResponseCacheLayer, ResponseCacheQueryMode,
    ResponseCacheService, DEFAULT_MAX_BODY_BYTES, DEFAULT_RESPONSE_CACHE_TTL,
};
#[cfg(feature = "cache-http")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache-http")))]
pub use idempotency::{
    idempotency, IdempotencyConfig, IdempotencyConflict, IdempotencyConflictFormatter,
    IdempotencyFingerprinter, IdempotencyKey, IdempotencyKeyScopeExtractor, IdempotencyLayer,
    IdempotencyService, DEFAULT_IDEMPOTENCY_TTL, DEFAULT_IN_FLIGHT_TTL,
    DEFAULT_MAX_IDEMPOTENCY_REQUEST_BYTES, DEFAULT_MAX_IDEMPOTENCY_RESPONSE_BYTES,
    IDEMPOTENCY_OPERATION_ID_HEADER,
};
pub use lock::{CacheLock, CacheLockRenewal};
pub use plugin::{CacheCapability, CachePlugin};
pub use sorted::SortedSet;
#[cfg(feature = "cache-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache-sql")))]
pub use sql::{cache_migrations, cache_migrations_for, SqlCacheBackend, SqlCacheStore};
pub use tables::{
    CacheTables, DEFAULT_ENTRIES_TABLE, DEFAULT_LOCKS_TABLE, DEFAULT_META_TABLE,
    DEFAULT_SORTED_SETS_TABLE,
};
pub use tags::{TaggedCache, TAG_GENERATION_TTL};
pub use topology::{CacheLocality, CacheScope};

pub type CacheKey = Arc<str>;
pub type CacheValue = Arc<[u8]>;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
