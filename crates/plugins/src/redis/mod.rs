//! 有界 Fred Redis/Valkey 连接池、超时换连与独立健康探测插件。

mod config;
mod cooldown;
mod ctx;
mod error;
mod lock;
mod plugin;
pub(crate) mod script;
mod tls;
mod url;

pub use config::RedisConfig;
#[cfg(feature = "redis-replicas")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis-replicas")))]
pub use config::RedisReplicaConfig;
pub use cooldown::CooldownDeduper;
pub use ctx::AppCtxRedis;
pub use error::{redis_error_of, RedisError};
pub use fred;
pub use fred::clients::Pool as RedisPool;
pub use lock::{DistributedLock, LockLease};
pub use plugin::{RedisCapability, RedisPlugin};

/// 转义 Redis Cluster hash tag 内的 `{`/`}`/`%`，防止动态键名破坏 `{...}` 槽位绑定。
#[allow(dead_code)]
pub(crate) fn escape_hash_tag(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '%' => escaped.push_str("%25"),
            '{' => escaped.push_str("%7B"),
            '}' => escaped.push_str("%7D"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

#[cfg(test)]
mod cooldown_tests;
#[cfg(test)]
mod lock_tests;
#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
