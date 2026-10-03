//! 为 kxed 提供基于 Moka 的有界本地 cache lifecycle。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod plugin;
mod topology;

use std::sync::Arc;

pub use config::CacheConfig;
pub use moka;
pub use plugin::{CacheCapability, CachePlugin};
pub use topology::CacheScope;

pub type CacheKey = Arc<str>;
pub type CacheValue = Arc<[u8]>;
pub type LocalCache = moka::future::Cache<CacheKey, CacheValue>;

#[cfg(test)]
mod tests;
