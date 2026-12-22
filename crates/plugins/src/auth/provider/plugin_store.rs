use super::{
    MemoryOAuthProviderStore, OAuthProviderBackendKind, OAuthProviderConfig, OAuthProviderService,
    OAuthProviderStore, OAuthProviderTables,
};
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{
    BatchLoopOptions, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use std::sync::Arc;
use std::time::Duration;

const CLEANUP_BATCH_LIMIT: usize = 500;
const CLEANUP_MAX_BATCHES_PER_TICK: usize = 20;

pub(super) fn spawn_background_workers(
    ctx: &PluginRun,
    service: Arc<OAuthProviderService>,
    logout_interval: Duration,
    cleanup_interval: Duration,
) -> PluginResult {
    if !ctx.has_background_workers() {
        tracing::warn!(
            target: "kxed::oauth_provider",
            role = %ctx.process_role(),
            "oauth_provider background workers (`oauth-provider-logout-relay` and `oauth-provider-cleanup`) are skipped because this process has no background workers; deploy at least one `server.role = \"worker\"` instance sharing the same oauth_provider store"
        );
    }
    let logout_service = Arc::clone(&service);
    ctx.spawn_batch_worker(
        "oauth-provider-logout-relay",
        BatchLoopOptions::fixed_delay(logout_interval).with_initial_delay(logout_interval),
        move |_| {
            let logout_service = Arc::clone(&logout_service);
            async move {
                let _ = logout_service.process_due_logout_deliveries(32).await;
            }
        },
    )?;
    ctx.spawn_batch_worker(
        "oauth-provider-cleanup",
        BatchLoopOptions::fixed_delay(cleanup_interval).with_initial_delay(cleanup_interval),
        move |batch| {
            let service = Arc::clone(&service);
            async move {
                if let Ok(now) = super::crypto::now_unix_secs() {
                    let cutoff = now.saturating_sub(3600);
                    for _ in 0..CLEANUP_MAX_BATCHES_PER_TICK {
                        if batch.should_yield() {
                            break;
                        }
                        match service
                            .store()
                            .purge_expired_batch(cutoff, CLEANUP_BATCH_LIMIT)
                            .await
                        {
                            Ok(0) | Err(_) => break,
                            Ok(_) => tokio::task::yield_now().await,
                        }
                    }
                }
            }
        },
    )
}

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

pub(super) fn database_is_process_local(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    #[cfg(any(feature = "auth-sql", feature = "seaorm"))]
    {
        if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            return Err(PluginError::config(
                "oauth_provider.backend=database requires SeaOrmPlugin",
            ));
        }
        Ok(probe
            .config::<crate::seaorm::DatabaseConfig>()?
            .is_process_local())
    }
    #[cfg(not(any(feature = "auth-sql", feature = "seaorm")))]
    {
        let _ = probe;
        Err(PluginError::config(
            "oauth_provider.backend=database requires `auth-sql` or `seaorm`",
        ))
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
