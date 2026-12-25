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
    AppCtxBroadcast, BroadcastBus, BroadcastChannelName, BroadcastError, BroadcastEvent,
    BroadcastSubscribeOptions, BroadcastSubscription, DEFAULT_BROADCAST_CAPACITY,
    RawBroadcastSubscription, broadcast_channel_name,
};
pub use cluster::{
    HASH_SLOT_COUNT, del_keys, escape_hash_tag, group_keys_by_slot, hash_tag, is_same_slot,
    key_slot, key_slot_bytes, mget_values, strip_or_escape_prefix, tagged_key,
};
pub use config::RedisConfig;
#[cfg(feature = "redis-replicas")]
pub use config::RedisReplicaConfig;
pub use ctx::AppCtxRedis;
pub use error::{RedisError, redis_error_of};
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
