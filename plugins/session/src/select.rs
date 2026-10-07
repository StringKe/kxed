use crate::layer::{build_transform, InstalledStore};
use crate::{SessionBackendKind, SessionConfig, SessionStoreLocality};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};

/// `SessionPlugin::new()` 按 `session.backend` 与 `RedisPlugin` 是否提供连接池选出的后端。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Memory,
    Redis,
}

impl Choice {
    pub(crate) fn locality(self) -> SessionStoreLocality {
        match self {
            Self::Memory => SessionStoreLocality::ProcessLocal,
            Self::Redis => SessionStoreLocality::Shared,
        }
    }
}

/// 只读配置与注册清单；预检与 start 都经这里选后端。
pub(crate) fn choose(probe: &ProcessLocalProbe, kind: SessionBackendKind) -> PluginResult<Choice> {
    match kind {
        SessionBackendKind::Memory => Ok(Choice::Memory),
        SessionBackendKind::Auto if pool_provided(probe)? => Ok(Choice::Redis),
        SessionBackendKind::Auto => Ok(Choice::Memory),
        SessionBackendKind::Redis if pool_provided(probe)? => Ok(Choice::Redis),
        SessionBackendKind::Redis => Err(redis_missing()),
    }
}

#[cfg(feature = "redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    kxed_plugin_redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

pub(crate) fn install(
    choice: Choice,
    ctx: &PluginRun,
    config: &SessionConfig,
) -> PluginResult<InstalledStore> {
    match choice {
        Choice::Memory => install_memory(config),
        #[cfg(feature = "redis")]
        Choice::Redis => {
            let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
            build_transform(
                crate::RedisStore::new(pool.as_ref().clone()),
                config,
                Default::default(),
            )
        }
        #[cfg(not(feature = "redis"))]
        Choice::Redis => {
            let _ = ctx;
            Err(redis_missing())
        }
    }
}

fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "redis") {
        "session.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "session.backend = \"redis\" requires the kxed feature `session-redis` (kxed-plugin-session feature `redis`)"
    })
}

fn install_memory(config: &SessionConfig) -> PluginResult<InstalledStore> {
    config
        .validate_memory_budget()
        .map_err(|error| PluginError::message(error.to_string()))?;
    let store = crate::MokaStore::new(
        config.memory.max_capacity,
        config.memory.anonymous_max_capacity,
    );
    let evicted = store.eviction_counters();
    build_transform(store, config, evicted)
}
