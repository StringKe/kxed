//! 为 kxed 提供基于 Fred 的 Redis 与 Valkey lifecycle。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod connections;
mod ctx;
mod error;
mod health;
mod plugin;
mod tls;
mod url;

pub use config::RedisConfig;
#[cfg(feature = "replicas")]
#[cfg_attr(docsrs, doc(cfg(feature = "replicas")))]
pub use config::RedisReplicaConfig;
pub use ctx::AppCtxRedis;
pub use error::{redis_error_of, RedisError};
pub use fred;
pub use fred::clients::Pool as RedisPool;
pub use plugin::{RedisCapability, RedisPlugin};

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
