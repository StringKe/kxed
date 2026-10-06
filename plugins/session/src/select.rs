use crate::layer::{build_transform, InstalledStore};
use crate::{SessionBackendKind, SessionConfig, SessionStoreLocality};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};

/// `SessionPlugin::new()` 按 `session.backend` 与本进程是否有 `RedisPool` 选出的 store。
pub(crate) enum Selected {
    Memory,
    #[cfg(feature = "redis")]
    Redis(kxed_plugin_redis::RedisPool),
}

impl Selected {
    pub(crate) fn locality(&self) -> SessionStoreLocality {
        match self {
            Self::Memory => SessionStoreLocality::ProcessLocal,
            #[cfg(feature = "redis")]
            Self::Redis(_) => SessionStoreLocality::Shared,
        }
    }

    pub(crate) fn install(self, config: &SessionConfig) -> PluginResult<InstalledStore> {
        match self {
            Self::Memory => install_memory(config),
            #[cfg(feature = "redis")]
            Self::Redis(pool) => {
                build_transform(crate::RedisStore::new(pool), config, Default::default())
            }
        }
    }
}

pub(crate) fn select(ctx: &PluginRun, kind: SessionBackendKind) -> PluginResult<Selected> {
    match kind {
        SessionBackendKind::Memory => Ok(Selected::Memory),
        SessionBackendKind::Auto => Ok(redis(ctx).unwrap_or(Selected::Memory)),
        SessionBackendKind::Redis => redis(ctx).ok_or_else(redis_missing),
    }
}

#[cfg(feature = "redis")]
fn redis(ctx: &PluginRun) -> Option<Selected> {
    let pool = ctx.app_state().get::<kxed_plugin_redis::RedisPool>()?;
    Some(Selected::Redis(pool.as_ref().clone()))
}

#[cfg(not(feature = "redis"))]
fn redis(_: &PluginRun) -> Option<Selected> {
    None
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
