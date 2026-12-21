#[cfg(feature = "redis-replicas")]
pub use kxed_plugins::redis::RedisReplicaConfig;
pub use kxed_plugins::redis::{
    cluster, del_keys, escape_hash_tag, fred, group_keys_by_slot, hash_tag, is_same_slot, key_slot,
    key_slot_bytes, mget_values, redis_error_of, strip_or_escape_prefix, tagged_key, AppCtxRedis,
    MemorySlotLeaseStore, RedisCapability, RedisConfig, RedisError, RedisPlugin, RedisPool,
    RedisSlotLeaseStore, SlotLease, SlotLeaseError, SlotLeaseFuture, SlotLeaseOptions,
    SlotLeasePool, SlotLeaseReleaseReason, SlotLeaseStore, SlotPoolHeartbeat, HASH_SLOT_COUNT,
};
