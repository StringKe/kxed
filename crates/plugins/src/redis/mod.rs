//! 有界 Fred Redis/Valkey 连接池、超时换连与独立健康探测插件。

pub mod broadcast;
pub mod cluster;
mod config;
mod ctx;
mod error;
mod plugin;
pub(crate) mod script;
pub mod slot_lease;
mod tls;
mod trace;
mod url;

pub use broadcast::{
    broadcast_channel_name, AppCtxBroadcast, BroadcastBus, BroadcastChannelName, BroadcastError,
    BroadcastEvent, BroadcastSubscribeOptions, BroadcastSubscription, RawBroadcastSubscription,
    DEFAULT_BROADCAST_CAPACITY,
};
pub use cluster::{
    del_keys, escape_hash_tag, group_keys_by_slot, hash_tag, is_same_slot, key_slot,
    key_slot_bytes, mget_values, strip_or_escape_prefix, tagged_key, HASH_SLOT_COUNT,
};
pub use config::RedisConfig;
#[cfg(feature = "redis-replicas")]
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

#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
