use crate::rollups::handle::Rollups;
use kxed_core::plugin::{PluginResult, PluginRun, PluginStopToken, ProcessLocalProbe};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const PROCESS_LOCAL_SCHEDULER: &str = "rollups.scheduler_enabled = true without a shared Redis CachePlugin only uses a process-local write lock, allowing cluster nodes to run overlapping rollup ticks; register CachePlugin with cache.backend = \"redis\" and RedisPlugin (feature `cache-redis`), disable rollups.scheduler_enabled on non-worker nodes, or set fabric.allow_process_local = [\"cache\"]";

pub(crate) async fn run_scheduler(rollups: Arc<Rollups>, stop: PluginStopToken) -> PluginResult {
    let poll = rollups
        .config()
        .tick_interval
        .min(Duration::from_secs(60))
        .max(Duration::from_secs(1));
    let mut interval = tokio::time::interval(poll);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            _ = interval.tick() => {
                if let Err(error) = rollups.run_tick().await {
                    tracing::warn!(error = %error, "scheduled rollup tick failed");
                }
                if let Err(error) = rollups.run_work(Some(1)).await {
                    tracing::warn!(error = %error, "scheduled rollup worker round failed");
                }
            }
        }
    }
}

#[cfg(feature = "cache")]
pub(crate) fn has_shared_cache_in_probe(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    if !probe.is_registered::<crate::cache::CachePlugin>() {
        return Ok(false);
    }
    let cache = probe.config::<crate::cache::CacheConfig>()?;
    match cache.backend {
        crate::cache::CacheBackendKind::Memory => Ok(false),
        crate::cache::CacheBackendKind::Redis => Ok(cfg!(feature = "cache-redis")),
        crate::cache::CacheBackendKind::Database => {
            #[cfg(feature = "cache-sql")]
            {
                if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
                    return Ok(false);
                }
                let database = probe.config::<crate::seaorm::DatabaseConfig>()?;
                Ok(!database.is_process_local())
            }
            #[cfg(not(feature = "cache-sql"))]
            {
                Ok(false)
            }
        }
    }
}

#[cfg(not(feature = "cache"))]
pub(crate) fn has_shared_cache_in_probe(_probe: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

pub(crate) fn enforce_cluster_lock_backend(
    ctx: &PluginRun,
    #[cfg(feature = "cache")] has_cache: bool,
) -> PluginResult {
    #[cfg(feature = "cache")]
    let shared_cache = has_cache
        && ctx
            .app_state()
            .get::<crate::cache::CacheScope>()
            .is_some_and(|scope| scope.locality() == crate::cache::CacheLocality::Shared);
    #[cfg(not(feature = "cache"))]
    let shared_cache = false;
    if shared_cache {
        return Ok(());
    }
    let Some(topology) = ctx.app_state().get::<ProcessTopology>() else {
        return Ok(());
    };
    let uses = [ProcessLocalUse::new(
        ProcessLocalSurface::Cache,
        PROCESS_LOCAL_SCHEDULER,
    )];
    topology.check_process_local(&uses)?;
    if !topology.acknowledges_process_local(ProcessLocalSurface::Cache) {
        topology.when_clustered(|| {
            tracing::warn!(
                "rollups: this process joined a cluster with rollups.scheduler_enabled = true without a shared Redis cache; {PROCESS_LOCAL_SCHEDULER}"
            );
        });
    }
    Ok(())
}
