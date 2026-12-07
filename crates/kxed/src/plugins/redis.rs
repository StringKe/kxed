#[cfg(feature = "redis-replicas")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis-replicas")))]
pub use kxed_plugins::redis::RedisReplicaConfig;
pub use kxed_plugins::redis::{
    fred, redis_error_of, AppCtxRedis, CooldownDeduper, DistributedLock, LockLease,
    RedisCapability, RedisConfig, RedisError, RedisPlugin, RedisPool,
};
