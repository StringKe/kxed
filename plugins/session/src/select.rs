use crate::cookie_keys::CookieKeys;
use crate::layer::{build_transform, InstalledStore};
use crate::{SessionBackendKind, SessionConfig, SessionStoreLocality};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};

/// `SessionPlugin::new()` 按 `session.backend` 选出的后端；作用域在选中后按依赖的配置判定。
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
        SessionBackendKind::Redis if pool_provided(probe)? => Ok(Choice::Redis),
        SessionBackendKind::Redis => Err(redis_missing()),
        SessionBackendKind::Database => database_locality(probe).map(Choice::Database),
    }
}

#[cfg(feature = "storage-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    kxed_plugin_redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "storage-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

#[cfg(feature = "storage-sql")]
pub(crate) fn database_locality(probe: &ProcessLocalProbe) -> PluginResult<SessionStoreLocality> {
    if !probe.is_registered::<kxed_plugin_seaorm::SeaOrmPlugin>() {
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

/// 组合 plugin 内嵌的数据库 store 固定存进 `SeaOrmPlugin` 的库，`session.backend` 只能不写或写 `database`。
#[cfg(feature = "storage-sql")]
pub(crate) fn check_embedded_database(
    probe: &ProcessLocalProbe,
    kind: SessionBackendKind,
) -> PluginResult {
    if probe.configured("session.backend")? && kind != SessionBackendKind::Database {
        return Err(PluginError::message(
            "this plugin keeps sessions in the SeaOrmPlugin database, so session.backend must be left unset or set to \"database\"",
        ));
    }
    if !probe.is_registered::<kxed_plugin_seaorm::SeaOrmPlugin>() {
        return Err(PluginError::message(
            "the embedded database session store requires SeaOrmPlugin: register SeaOrmPlugin (kxed::plugins::seaorm) and set database.url",
        ));
    }
    Ok(())
}

pub(crate) async fn install(
    choice: Choice,
    ctx: &PluginRun,
    config: &SessionConfig,
    keys: Option<CookieKeys>,
) -> PluginResult<InstalledStore> {
    match choice {
        Choice::Memory => install_memory(config, keys),
        #[cfg(feature = "storage-redis")]
        Choice::Redis => {
            let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
            build_transform(
                crate::RedisSessionStore::new(pool.as_ref().clone()),
                config,
                keys,
                Default::default(),
            )
        }
        #[cfg(not(feature = "storage-redis"))]
        Choice::Redis => Err(redis_missing()),
        #[cfg(feature = "storage-sql")]
        Choice::Database(_) => install_database(ctx, config, keys).await,
        #[cfg(not(feature = "storage-sql"))]
        Choice::Database(_) => {
            let _ = (ctx, keys);
            Err(database_missing())
        }
    }
}

/// 在 `SeaOrmPlugin` 的连接上建 `kxed_session_records` 表并构造 store。
#[cfg(feature = "storage-sql")]
pub(crate) async fn install_database(
    ctx: &PluginRun,
    config: &SessionConfig,
    keys: Option<CookieKeys>,
) -> PluginResult<InstalledStore> {
    let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
    crate::SqlSessionStore::migrate(&database)
        .await
        .map_err(|error| PluginError::context("session table migration", error))?;
    let store = crate::SqlSessionStore::new((*database).clone())
        .await
        .map_err(|error| PluginError::context("session store", error))?;
    build_transform(store, config, keys, Default::default())
}

fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "storage-redis") {
        "session.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "session.backend = \"redis\" requires the kxed feature `session-redis` (kxed-plugin-session feature `storage-redis`)"
    })
}

fn database_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "storage-sql") {
        "session.backend = \"database\" requires SeaOrmPlugin: register SeaOrmPlugin (kxed::plugins::seaorm) and set database.url"
    } else {
        "session.backend = \"database\" requires the kxed feature `session` together with any `seaorm-*` feature (kxed-plugin-session feature `storage-sqlite`, `storage-postgres` or `storage-mysql`) and a registered SeaOrmPlugin"
    })
}

fn install_memory(
    config: &SessionConfig,
    keys: Option<CookieKeys>,
) -> PluginResult<InstalledStore> {
    let store = crate::MemorySessionStore::new(
        config.memory.max_entries,
        config.memory.max_anonymous_entries,
    );
    let evicted = store.eviction_counters();
    build_transform(store, config, keys, evicted)
}
