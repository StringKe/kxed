use super::{
    MemoryOAuthProviderStore, OAuthProviderBackendKind, OAuthProviderConfig, OAuthProviderStore,
    OAuthProviderTables,
};
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};
use std::sync::Arc;

pub(super) fn check_backend_dependencies(
    config: &OAuthProviderConfig,
    probe: &ProcessLocalProbe,
) -> PluginResult {
    match config.backend {
        OAuthProviderBackendKind::Memory => Ok(()),
        OAuthProviderBackendKind::Database => {
            #[cfg(any(feature = "auth-sql", feature = "seaorm"))]
            {
                if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
                    return Err(PluginError::config(
                        "oauth_provider.backend=database requires SeaOrmPlugin",
                    ));
                }
                Ok(())
            }
            #[cfg(not(any(feature = "auth-sql", feature = "seaorm")))]
            {
                let _ = probe;
                Err(PluginError::config(
                    "oauth_provider.backend=database requires `auth-sql` or `seaorm`",
                ))
            }
        }
        OAuthProviderBackendKind::Redis => {
            #[cfg(any(feature = "auth-redis", feature = "redis"))]
            {
                if !probe.is_registered::<crate::redis::RedisPlugin>() {
                    return Err(PluginError::config(
                        "oauth_provider.backend=redis requires RedisPlugin",
                    ));
                }
                Ok(())
            }
            #[cfg(not(any(feature = "auth-redis", feature = "redis")))]
            {
                let _ = probe;
                Err(PluginError::config(
                    "oauth_provider.backend=redis requires `auth-redis` or `redis`",
                ))
            }
        }
    }
}

pub(super) async fn resolve_store(
    ctx: &PluginRun,
    config: &OAuthProviderConfig,
    custom: Option<&Arc<dyn OAuthProviderStore>>,
    tables: &OAuthProviderTables,
    actor_id: ActorIdKind,
) -> PluginResult<Arc<dyn OAuthProviderStore>> {
    if let Some(store) = custom {
        return Ok(Arc::clone(store));
    }
    match config.backend {
        OAuthProviderBackendKind::Memory => Ok(Arc::new(MemoryOAuthProviderStore::new())),
        OAuthProviderBackendKind::Database => {
            #[cfg(any(feature = "auth-sql", feature = "seaorm"))]
            {
                let db = ctx.require_state::<crate::seaorm::DatabaseConnection>()?;
                let sql = super::SqlOAuthProviderStore::with_tables(
                    (*db).clone(),
                    tables.clone(),
                    actor_id,
                );
                if !kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
                    sql.ensure_schema()
                        .await
                        .map_err(|err| PluginError::message(err.to_string()))?;
                }
                Ok(Arc::new(sql))
            }
            #[cfg(not(any(feature = "auth-sql", feature = "seaorm")))]
            {
                let _ = (ctx, tables, actor_id);
                Err(PluginError::config(
                    "oauth_provider.backend=database requires `auth-sql` or `seaorm`",
                ))
            }
        }
        OAuthProviderBackendKind::Redis => {
            #[cfg(any(feature = "auth-redis", feature = "redis"))]
            {
                let pool = ctx.require_state::<crate::redis::RedisPool>()?;
                let mut redis = super::RedisOAuthProviderStore::new((*pool).clone());
                let prefix = config.redis_key_prefix.clone().or_else(|| {
                    ctx.config::<kxed_core::crypto::AppConfig>()
                        .ok()
                        .and_then(|app| {
                            app.effective_slug()
                                .map(|_| app.redis_prefix("oauth_provider"))
                        })
                });
                if let Some(prefix) = prefix {
                    redis = redis
                        .with_key_prefix(prefix)
                        .map_err(|err| PluginError::config(err.to_string()))?;
                }
                Ok(Arc::new(redis))
            }
            #[cfg(not(any(feature = "auth-redis", feature = "redis")))]
            {
                let _ = (ctx, tables, actor_id);
                Err(PluginError::config(
                    "oauth_provider.backend=redis requires `auth-redis` or `redis`",
                ))
            }
        }
    }
}
