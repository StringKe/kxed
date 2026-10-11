use crate::layer::{build_transform, InstalledStore};
use crate::{SessionBackendKind, SessionConfig, SessionStoreLocality};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};

/// `SessionPlugin::new()` 按 `session.backend` 与已注册的 `RedisPlugin`、`SeaOrmPlugin` 选出的后端。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Memory,
    Redis,
    /// 作用域按 `database.url` 判定：内存 SQLite 只在本进程内。
    Database(SessionStoreLocality),
}

impl Choice {
    pub(crate) fn locality(self) -> SessionStoreLocality {
        match self {
            Self::Memory => SessionStoreLocality::ProcessLocal,
            Self::Redis => SessionStoreLocality::Shared,
            Self::Database(locality) => locality,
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
        SessionBackendKind::Database => database_locality(probe).map(Choice::Database),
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

#[cfg(feature = "storage-sql")]
pub(crate) fn database_locality(probe: &ProcessLocalProbe) -> PluginResult<SessionStoreLocality> {
    if !probe.registered::<kxed_plugin_seaorm::SeaOrmPlugin>() {
        return Err(database_missing());
    }
    let database = probe.config::<kxed_plugin_seaorm::DatabaseConfig>()?;
    Ok(if database.is_process_local() {
        SessionStoreLocality::ProcessLocal
    } else {
        SessionStoreLocality::Shared
    })
}

#[cfg(not(feature = "storage-sql"))]
fn database_locality(_: &ProcessLocalProbe) -> PluginResult<SessionStoreLocality> {
    Err(database_missing())
}

pub(crate) async fn install(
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
        Choice::Redis => Err(redis_missing()),
        #[cfg(feature = "storage-sql")]
        Choice::Database(_) => install_database(ctx, config).await,
        #[cfg(not(feature = "storage-sql"))]
        Choice::Database(_) => {
            let _ = ctx;
            Err(database_missing())
        }
    }
}

/// 在 `SeaOrmPlugin` 的连接上建 `kxed_session_records` 表并构造 store。
#[cfg(feature = "storage-sql")]
pub(crate) async fn install_database(
    ctx: &PluginRun,
    config: &SessionConfig,
) -> PluginResult<InstalledStore> {
    let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
    crate::SqlSessionStore::migrate(&database)
        .await
        .map_err(|error| PluginError::context("session table migration", error))?;
    let store = crate::SqlSessionStore::new((*database).clone())
        .await
        .map_err(|error| PluginError::context("session store", error))?;
    build_transform(store, config, Default::default())
}

fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "redis") {
        "session.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "session.backend = \"redis\" requires the kxed feature `session-redis` (kxed-plugin-session feature `redis`)"
    })
}

fn database_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "storage-sql") {
        "session.backend = \"database\" requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `session-sqlite`, `session-postgres` and `session-mysql` alone do not export kxed::plugins::seaorm"
    } else {
        "session.backend = \"database\" requires SeaOrmPlugin: enable any kxed `seaorm-*` feature (kxed-plugin-session feature `storage-sqlite`, `storage-postgres` or `storage-mysql`) and register SeaOrmPlugin"
    })
}

fn install_memory(config: &SessionConfig) -> PluginResult<InstalledStore> {
    let store = crate::MokaStore::new(
        config.memory.max_capacity,
        config.memory.anonymous_max_capacity,
    );
    let evicted = store.eviction_counters();
    build_transform(store, config, evicted)
}
