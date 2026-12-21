use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::{CookieKeys, CookieSessionKeys};
use crate::session::layer::{build_transform, InstalledStore};
use crate::session::store::cookie::build_cookie_transform;
use crate::session::{SessionBackendKind, SessionConfig, SessionStoreLocality, SessionTables};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};

/// `SessionPlugin::new()` 根据 `session.backend` 解析出的后端及拓扑局域性。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Memory,
    Redis,
    /// 局域性由 `database.url` 决定：内存 SQLite 仅在当前进程内可见。
    Database(SessionStoreLocality),
    /// AEAD 加密客户端 Cookie 会话，跨实例天然共享。
    Cookie,
}

impl Choice {
    pub(crate) fn locality(self) -> SessionStoreLocality {
        match self {
            Self::Memory => SessionStoreLocality::ProcessLocal,
            Self::Redis | Self::Cookie => SessionStoreLocality::Shared,
            Self::Database(locality) => locality,
        }
    }
}

/// 同时供配置预检与运行期启动复用的后端选择逻辑。
pub(crate) fn choose(probe: &ProcessLocalProbe, kind: SessionBackendKind) -> PluginResult<Choice> {
    match kind {
        SessionBackendKind::Memory => Ok(Choice::Memory),
        SessionBackendKind::Redis if pool_provided(probe)? => Ok(Choice::Redis),
        SessionBackendKind::Redis => Err(redis_missing()),
        SessionBackendKind::Database => database_locality(probe).map(Choice::Database),
        SessionBackendKind::Cookie => Ok(Choice::Cookie),
    }
}

#[cfg(feature = "session-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    crate::redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "session-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
pub(crate) fn database_locality(probe: &ProcessLocalProbe) -> PluginResult<SessionStoreLocality> {
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(database_missing());
    }
    let database = probe.config::<crate::seaorm::DatabaseConfig>()?;
    Ok(if database.is_process_local() {
        SessionStoreLocality::ProcessLocal
    } else {
        SessionStoreLocality::Shared
    })
}

#[cfg(not(any(feature = "session-sql", all(feature = "session", feature = "seaorm"))))]
fn database_locality(_: &ProcessLocalProbe) -> PluginResult<SessionStoreLocality> {
    Err(database_missing())
}

/// 校验内嵌客户端 AEAD Cookie 会话模式：`session.backend` 仅允许省略或显式设为 `cookie`。
pub(crate) fn check_embedded_cookie(
    probe: &ProcessLocalProbe,
    kind: SessionBackendKind,
) -> PluginResult {
    if probe.configured("session.backend")? && kind != SessionBackendKind::Cookie {
        return Err(PluginError::message(
            "this plugin uses client-side AEAD cookie sessions, so session.backend must be left unset or set to \"cookie\"",
        ));
    }
    Ok(())
}

/// 校验内嵌数据库会话模式：`session.backend` 仅允许省略或显式设为 `database`。
#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
pub(crate) fn check_embedded_database(
    probe: &ProcessLocalProbe,
    kind: SessionBackendKind,
) -> PluginResult {
    if probe.configured("session.backend")? && kind != SessionBackendKind::Database {
        return Err(PluginError::message(
            "this plugin keeps sessions in the SeaOrmPlugin database, so session.backend must be left unset or set to \"database\"",
        ));
    }
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(PluginError::message(
            "the embedded database session store requires SeaOrmPlugin: register SeaOrmPlugin (kxed::plugins::seaorm) and set database.url",
        ));
    }
    Ok(())
}

#[expect(clippy::too_many_arguments)]
pub(crate) async fn install(
    choice: Choice,
    ctx: &PluginRun,
    config: &SessionConfig,
    base_cookie: CookieSpec,
    keys: Option<CookieKeys>,
    cookie_keys: Option<(usize, CookieSessionKeys)>,
    session_namespace: Option<&str>,
    tables: &SessionTables,
) -> PluginResult<InstalledStore> {
    match choice {
        Choice::Memory => install_memory(config, base_cookie, keys),
        #[cfg(feature = "session-redis")]
        Choice::Redis => {
            let pool = ctx.require_state::<crate::redis::RedisPool>()?;
            let app = ctx.config::<kxed_core::crypto::AppConfig>()?;
            let prefix = session_namespace
                .map(str::to_owned)
                .or_else(|| app.cookie_prefix());
            let store = match prefix {
                Some(prefix) => {
                    crate::session::RedisSessionStore::with_namespace(pool.as_ref().clone(), prefix)
                }
                None => crate::session::RedisSessionStore::new(pool.as_ref().clone()),
            };
            build_transform(store, config, base_cookie, keys, Default::default())
        }
        #[cfg(not(feature = "session-redis"))]
        Choice::Redis => Err(redis_missing()),
        #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
        Choice::Database(_) => {
            install_database(ctx, config, base_cookie, keys, session_namespace, tables).await
        }
        #[cfg(not(any(feature = "session-sql", all(feature = "session", feature = "seaorm"))))]
        Choice::Database(_) => {
            let _ = (ctx, base_cookie, keys, session_namespace, tables);
            Err(database_missing())
        }
        Choice::Cookie => {
            let (max_record_bytes, cookie_keys) = cookie_keys.ok_or_else(|| {
                PluginError::message("cookie session keys were not resolved before install")
            })?;
            build_cookie_transform(config, base_cookie, max_record_bytes, cookie_keys)
        }
    }
}

#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
pub(crate) async fn install_database(
    ctx: &PluginRun,
    config: &SessionConfig,
    base_cookie: CookieSpec,
    keys: Option<CookieKeys>,
    session_namespace: Option<&str>,
    tables: &SessionTables,
) -> PluginResult<InstalledStore> {
    let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
    if !kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
        crate::session::SqlSessionStore::migrate_with_tables(&database, tables)
            .await
            .map_err(|error| PluginError::context("session table migration", error))?;
    }
    let store = crate::session::SqlSessionStore::new((*database).clone())
        .await
        .map_err(|error| PluginError::context("session store", error))?
        .with_tables(tables.clone())
        .map_err(|error| PluginError::config(error.to_string()))?;
    let store = match session_namespace {
        Some(ns) => store.with_namespace(ns),
        None => store,
    };
    build_transform(store, config, base_cookie, keys, Default::default())
}

fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "session-redis") {
        "session.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "session.backend = \"redis\" requires the kxed feature `session-redis` or `cluster-backends` (kxed-plugins feature `session-redis`)"
    })
}

fn database_missing() -> PluginError {
    PluginError::message(
        if cfg!(any(
            feature = "session-sql",
            all(feature = "session", feature = "seaorm")
        )) {
            "session.backend = \"database\" requires SeaOrmPlugin: register SeaOrmPlugin (kxed::plugins::seaorm) and set database.url"
        } else {
            "session.backend = \"database\" requires the kxed feature `session` together with any `seaorm-*` feature (or kxed-plugins feature `session-sql`) and a registered SeaOrmPlugin"
        },
    )
}

fn install_memory(
    config: &SessionConfig,
    base_cookie: CookieSpec,
    keys: Option<CookieKeys>,
) -> PluginResult<InstalledStore> {
    let store = crate::session::MemorySessionStore::new(
        config.memory.max_entries,
        config.memory.max_anonymous_entries,
    );
    let evicted = store.eviction_counters();
    build_transform(store, config, base_cookie, keys, evicted)
}
