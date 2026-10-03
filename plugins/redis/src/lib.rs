//! 为 kxed 提供基于 Fred 的 Redis 与 Valkey lifecycle。

mod config;
mod connections;
mod health;
mod plugin;
mod tls;
mod url;

pub use config::RedisConfig;
#[cfg(feature = "replicas")]
pub use config::ReplicaSection;
pub use fred;
pub use fred::clients::Pool as RedisPool;
pub use plugin::{RedisCapability, RedisPlugin};

#[cfg(test)]
mod tests;
