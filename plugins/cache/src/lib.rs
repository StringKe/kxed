//! 为 kxed 提供 cache lifecycle：进程内有界 moka 后端，或经 Redis plugin 的全集群共享后端。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod compute;
mod config;
mod ctx;
mod error;
mod handle;
mod local;
mod lock;
mod plugin;
#[cfg(feature = "storage-redis")]
mod redis;
mod stale;
mod tags;
mod topology;
mod webhook;

use std::sync::Arc;

pub use config::{CacheBackendKind, CacheConfig, CacheRedisConfig};
pub use ctx::AppCtxCache;
pub use error::CacheError;
pub use handle::{Cache, CacheUsage, MAX_KEY_BYTES, MAX_TTL};
pub use lock::CacheLock;
pub use plugin::{CacheCapability, CachePlugin};
pub use tags::{TaggedCache, TAG_GENERATION_TTL};
pub use topology::{CacheLocality, CacheScope};
pub use webhook::WEBHOOK_PROCESSING_TTL;

pub type CacheKey = Arc<str>;
pub type CacheValue = Arc<[u8]>;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
