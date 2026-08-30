//! 为 kxed 提供基于 Fred 的 Redis 与 Valkey lifecycle。

mod config;
mod plugin;

pub use config::RedisConfig;
pub use fred;
pub use fred::clients::Pool as RedisPool;
pub use plugin::{RedisCapability, RedisPlugin};

#[cfg(test)]
mod tests;
