//! 为 kxed 提供基于 Fred 的 Redis 与 Valkey lifecycle。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod connections;
mod ctx;
mod health;
mod plugin;
mod tls;
mod url;

pub use config::RedisConfig;
#[cfg(feature = "replicas")]
#[cfg_attr(docsrs, doc(cfg(feature = "replicas")))]
pub use config::RedisReplicaConfig;
pub use ctx::AppCtxRedis;
pub use fred;
pub use fred::clients::Pool as RedisPool;
pub use plugin::{RedisCapability, RedisPlugin};

#[cfg(test)]
mod tests;
