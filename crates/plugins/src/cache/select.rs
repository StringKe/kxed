//! `CachePlugin` 后端选择与配置诊断辅助，供预检、`build` 与 `start` 共用。

use crate::cache::{CacheBackendKind, CacheLocality};
#[cfg(feature = "cache-redis")]
use crate::cache::{CacheConfig, CacheScope};
use kxed_core::plugin::{PluginError, PluginResult, ProcessLocalProbe};

/// `cache.backend` 选出的后端。
#[derive(Clone, Copy)]
pub(super) enum Choice {
    Memory,
    Redis,
    Database(CacheLocality),
}

impl Choice {
    pub(super) fn locality(self) -> CacheLocality {
        match self {
            Self::Memory => CacheLocality::ProcessLocal,
            Self::Redis => CacheLocality::Shared,
            Self::Database(locality) => locality,
        }
    }
}

/// 只读配置与注册清单；预检、`build` 与 `start` 都经这里选后端。
pub(super) fn choose(probe: &ProcessLocalProbe, kind: CacheBackendKind) -> PluginResult<Choice> {
    match kind {
        CacheBackendKind::Memory => Ok(Choice::Memory),
        CacheBackendKind::Redis if pool_provided(probe)? => Ok(Choice::Redis),
        CacheBackendKind::Redis => Err(redis_missing()),
        CacheBackendKind::Database => database_locality(probe).map(Choice::Database),
    }
}

pub(super) fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "cache-redis") {
        "cache.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "cache.backend = \"redis\" requires the kxed feature `cache-redis` or `cluster-backends` (kxed-plugins feature `cache-redis`)"
    })
}

pub(super) fn database_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "cache-sql") {
        "cache.backend = \"database\" requires SeaOrmPlugin: register SeaOrmPlugin (kxed::plugins::seaorm) and set database.url"
    } else {
        "cache.backend = \"database\" requires the kxed feature `cache-sql` (kxed-plugins feature `cache-sql`) and a registered SeaOrmPlugin"
    })
}

#[cfg(feature = "cache-sql")]
fn database_locality(probe: &ProcessLocalProbe) -> PluginResult<CacheLocality> {
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(database_missing());
    }
    let database = probe.config::<crate::seaorm::DatabaseConfig>()?;
    Ok(if database.is_process_local() {
        CacheLocality::ProcessLocal
    } else {
        CacheLocality::Shared
    })
}

#[cfg(not(feature = "cache-sql"))]
fn database_locality(_: &ProcessLocalProbe) -> PluginResult<CacheLocality> {
    Err(database_missing())
}

#[cfg(feature = "cache-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    crate::redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "cache-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

/// 期限已由 [`kxed_core::plugin::Plugin::check_type_config`] 保证至少有一个。
#[cfg(feature = "cache-redis")]
pub(super) fn redis_backend(
    pool: crate::redis::RedisPool,
    config: &CacheConfig,
    prefix: &str,
    scope: &CacheScope,
) -> crate::cache::redis::RedisCache {
    use crate::cache::redis::{Expire, RedisCache};
    let expire = Expire {
        live: config.time_to_live,
        idle: config.time_to_idle,
    };
    let redis = &config.redis;
    RedisCache::new(
        pool,
        prefix,
        expire,
        redis.max_value_bytes,
        redis.generation_refresh_interval,
        scope.unknown_format(),
    )
}
