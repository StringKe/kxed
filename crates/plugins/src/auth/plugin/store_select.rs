use crate::auth::{AuthBackendKind, AuthConfig, AuthStore, MemoryAuthStore, SharedAuthStore};
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::GuardName;

const DEFAULT_MEMORY_CAPACITY: usize = 65_536;

/// 认证记录存储声明：现成实例、按 `auth.backend` 自动装配，或显式绑定 Redis / SeaORM 后端。
#[derive(Clone)]
pub(crate) enum GuardStore {
    Ready(SharedAuthStore),
    Configured,
    #[cfg(feature = "auth-redis")]
    Redis,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    Database,
}

impl GuardStore {
    pub(crate) fn is_process_local(&self, probe: &ProcessLocalProbe) -> PluginResult<bool> {
        match self {
            Self::Ready(store) => Ok(store.is_process_local()),
            #[cfg(feature = "auth-redis")]
            Self::Redis => Ok(false),
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            Self::Database => database_is_process_local(probe),
            Self::Configured => match probe.config::<AuthConfig>()?.backend {
                AuthBackendKind::Memory => Ok(true),
                AuthBackendKind::Redis => Ok(false),
                AuthBackendKind::Database => database_is_process_local(probe),
            },
        }
    }

    pub(crate) fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        match self {
            Self::Ready(_) => Ok(()),
            #[cfg(feature = "auth-redis")]
            Self::Redis => check_redis(probe),
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            Self::Database => Ok(()),
            Self::Configured => match probe.config::<AuthConfig>()?.backend {
                AuthBackendKind::Memory => Ok(()),
                AuthBackendKind::Redis => check_redis(probe),
                AuthBackendKind::Database => check_database(probe),
            },
        }
    }

    pub(crate) async fn resolve(
        &self,
        ctx: &PluginRun,
        guard: &GuardName,
        actor_id: ActorIdKind,
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        auth_tables: &crate::auth::stateful::AuthTables,
    ) -> PluginResult<SharedAuthStore> {
        match self {
            Self::Ready(store) => Ok(store.clone()),
            #[cfg(feature = "auth-redis")]
            Self::Redis => redis_store(ctx, guard),
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            Self::Database => database_store(ctx, guard, actor_id, auth_tables).await,
            Self::Configured => match ctx.config::<AuthConfig>()?.backend {
                AuthBackendKind::Memory => {
                    let store = MemoryAuthStore::new(DEFAULT_MEMORY_CAPACITY)
                        .map_err(|error| PluginError::context("authentication store", error))?;
                    Ok(SharedAuthStore::new(store))
                }
                AuthBackendKind::Redis => resolve_redis(ctx, guard),
                AuthBackendKind::Database => {
                    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
                    {
                        resolve_database(ctx, guard, actor_id, auth_tables).await
                    }
                    #[cfg(not(any(
                        feature = "auth-sql",
                        all(feature = "auth", feature = "seaorm")
                    )))]
                    {
                        resolve_database(ctx, guard, actor_id).await
                    }
                }
            },
        }
    }
}

fn check_redis(probe: &ProcessLocalProbe) -> PluginResult {
    #[cfg(feature = "auth-redis")]
    {
        if crate::redis::RedisPlugin::provides_pool(probe)? {
            return Ok(());
        }
    }
    let _ = probe;
    Err(redis_missing())
}

fn check_database(probe: &ProcessLocalProbe) -> PluginResult {
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    {
        if probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            return Ok(());
        }
    }
    let _ = probe;
    Err(database_missing())
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
fn database_is_process_local(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(database_missing());
    }
    Ok(probe
        .config::<crate::seaorm::DatabaseConfig>()?
        .is_process_local())
}

#[cfg(not(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))]
fn database_is_process_local(_probe: &ProcessLocalProbe) -> PluginResult<bool> {
    Err(database_missing())
}

#[cfg(feature = "auth-redis")]
fn redis_store(ctx: &PluginRun, guard: &GuardName) -> PluginResult<SharedAuthStore> {
    let pool = ctx.require_state::<crate::redis::RedisPool>()?;
    let auth = ctx.config::<AuthConfig>()?;
    let app = ctx.config::<kxed_core::crypto::AppConfig>()?;
    #[cfg(feature = "auth-session")]
    let sso_namespace = ctx
        .process_local_probe()
        .ok()
        .and_then(|probe| crate::session::overrides::resolve_overrides(&probe, None).ok())
        .and_then(|overrides| overrides.session_namespace);
    #[cfg(not(feature = "auth-session"))]
    let sso_namespace: Option<String> = None;
    let prefix = auth
        .redis_key_prefix
        .clone()
        .or(sso_namespace)
        .unwrap_or_else(|| app.namespace("kxed"));
    let store = crate::auth::RedisAuthStore::new(pool.as_ref().clone(), guard.as_str())
        .and_then(|store| store.with_key_prefix(prefix))
        .map_err(|error| PluginError::context("authentication redis store", error))?;
    Ok(SharedAuthStore::new(store))
}

fn resolve_redis(ctx: &PluginRun, guard: &GuardName) -> PluginResult<SharedAuthStore> {
    #[cfg(feature = "auth-redis")]
    {
        redis_store(ctx, guard)
    }
    #[cfg(not(feature = "auth-redis"))]
    {
        let _ = (ctx, guard);
        Err(redis_missing())
    }
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
async fn database_store(
    ctx: &PluginRun,
    guard: &GuardName,
    actor_id: ActorIdKind,
    auth_tables: &crate::auth::stateful::AuthTables,
) -> PluginResult<SharedAuthStore> {
    let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
    crate::auth::SqlAuthStore::migrate_explained_with_tables(&database, actor_id, auth_tables)
        .await
        .map_err(|error| PluginError::context("authentication table migration", error))?;
    let store = crate::auth::SqlAuthStore::new_with_tables(
        (*database).clone(),
        guard.as_str(),
        auth_tables.clone(),
    )
    .await
    .map_err(|error| PluginError::context("authentication store", error))?;
    Ok(SharedAuthStore::new(store))
}

async fn resolve_database(
    ctx: &PluginRun,
    guard: &GuardName,
    actor_id: ActorIdKind,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    auth_tables: &crate::auth::stateful::AuthTables,
) -> PluginResult<SharedAuthStore> {
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    {
        database_store(ctx, guard, actor_id, auth_tables).await
    }
    #[cfg(not(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))]
    {
        let _ = (ctx, guard, actor_id);
        Err(database_missing())
    }
}

fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "auth-redis") {
        "AuthPlugin::with_redis or auth.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "auth.backend = \"redis\" requires the kxed feature `auth-redis` or `cluster-backends` (kxed-plugins feature `auth-redis`)"
    })
}

fn database_missing() -> PluginError {
    PluginError::message(
        if cfg!(any(
            feature = "auth-sql",
            all(feature = "auth", feature = "seaorm")
        )) {
            "auth.backend = \"database\" requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature"
        } else {
            "auth.backend = \"database\" requires the kxed feature `auth` together with any `seaorm-*` feature (or kxed-plugins feature `auth-sql`) and a registered SeaOrmPlugin"
        },
    )
}
