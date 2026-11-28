#[cfg(feature = "redis-replicas")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis-replicas")))]
pub use kxed_plugin_redis::RedisReplicaConfig;
pub use kxed_plugin_redis::{
    fred, redis_error_of, AppCtxRedis, RedisCapability, RedisConfig, RedisError, RedisPlugin,
    RedisPool,
};
