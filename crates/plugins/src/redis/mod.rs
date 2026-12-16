//! 有界 Fred Redis/Valkey 连接池、超时换连与独立健康探测插件。

mod config;
mod ctx;
mod error;
mod plugin;
pub(crate) mod script;
pub mod slot_lease;
mod tls;
mod trace;
mod url;

pub use config::RedisConfig;
#[cfg(feature = "redis-replicas")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis-replicas")))]
pub use config::RedisReplicaConfig;
pub use ctx::AppCtxRedis;
pub use error::{redis_error_of, RedisError};
pub use fred;
pub use fred::clients::Pool as RedisPool;
pub use plugin::{RedisCapability, RedisPlugin};
pub use slot_lease::{
    MemorySlotLeaseStore, RedisSlotLeaseStore, SlotLease, SlotLeaseError, SlotLeaseFuture,
    SlotLeaseOptions, SlotLeasePool, SlotLeaseReleaseReason, SlotLeaseStore, SlotPoolHeartbeat,
};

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
mod tests;

#[cfg(doctest)]
mod readme_examples {}
