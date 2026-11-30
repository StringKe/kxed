//! 统一缓存与互斥锁插件：支持进程内有界 Moka 后端与基于 Redis 连接池的跨进程共享后端。

mod config;
mod ctx;
mod error;
mod handle;
mod local;
mod lock;
mod plugin;
#[cfg(feature = "cache-redis")]
mod redis;
mod sorted;
mod tags;
mod topology;

use std::sync::Arc;

pub use config::{CacheBackendKind, CacheConfig, CacheRedisConfig};
pub use ctx::AppCtxCache;
pub use error::CacheError;
pub use handle::{Cache, CacheUsage, MAX_KEY_BYTES, MAX_TTL, WEBHOOK_PROCESSING_TTL};
pub use lock::{CacheLock, CacheLockRenewal};
pub use plugin::{CacheCapability, CachePlugin};
pub use sorted::SortedSet;
pub use tags::{TaggedCache, TAG_GENERATION_TTL};
pub use topology::{CacheLocality, CacheScope};

pub type CacheKey = Arc<str>;
pub type CacheValue = Arc<[u8]>;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
