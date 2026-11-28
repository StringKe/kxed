//! `fabric.discovery.mode = "storage"` 的宿主循环：复用 `TaskService` 的共享 SQL / Redis 控制表登记本机 `gossip_advertise` 并拉取存活对端地址注入 `FabricHandle`。

use crate::plugin::{PluginError, PluginResult, PluginRun, PluginStopToken};
use crate::runtime::TaskStorageBackend;
use kxed_runtime::fabric::{FabricDiscoveryMode, FabricHandle};
use kxed_runtime::task::TaskService;
use std::sync::Arc;
use std::time::Duration;

const PEER_SEED_TTL: Duration = Duration::from_secs(30);
const BOOTSTRAP_SYNC_INTERVAL: Duration = Duration::from_millis(500);
const STEADY_SYNC_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) fn check_configured(
    mode: FabricDiscoveryMode,
    task_storage: &TaskStorageBackend,
    has_custom_task_store: bool,
) -> PluginResult {
    if mode != FabricDiscoveryMode::Storage || has_custom_task_store {
        return Ok(());
    }
    let shared = match task_storage {
        TaskStorageBackend::Memory => false,
        #[cfg(feature = "task-sql")]
        TaskStorageBackend::Sql(config) => !config.is_default_or_memory(),
        #[cfg(feature = "task-sql")]
        TaskStorageBackend::Business(config) => !config.is_memory(),
        #[cfg(feature = "task-redis")]
        TaskStorageBackend::Redis(_) => true,
    };
    if shared {
        Ok(())
    } else {
        Err(PluginError::config(
            "fabric.discovery.mode = \"storage\" requires a shared database.url or tasks.storage.url (PostgreSQL, MySQL, Redis, or an explicit shared SQLite path)",
        ))
    }
}

pub(crate) fn spawn(
    ctx: &PluginRun,
    fabric: FabricHandle,
    service: Arc<TaskService>,
) -> PluginResult {
    if !service.has_shared_control() {
        return Err(PluginError::config(
            "fabric.discovery.mode = \"storage\" requires a shared control store (set database.url or tasks.storage.url)",
        ));
    }
    let stop = ctx.stop_token();
    ctx.spawn("fabric-storage-discovery", sync_loop(fabric, service, stop))
}

async fn sync_loop(
    fabric: FabricHandle,
    service: Arc<TaskService>,
    stop: PluginStopToken,
) -> PluginResult {
    let Some(gossip_addr) = fabric.gossip_advertise() else {
        stop.cancelled().await;
        return Ok(());
    };
    let cluster_id = fabric.cluster_id().to_owned();
    let node_hex = fabric.local_id().hex();
    let mut interval = tokio::time::interval(BOOTSTRAP_SYNC_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_sync = None::<tokio::time::Instant>;
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => {
                service.remove_peer_seed(&cluster_id, &node_hex).await;
                return Ok(());
            }
            _ = interval.tick() => {}
        }
        let formed = fabric.session_count() > 0;
        let wait = if formed {
            STEADY_SYNC_INTERVAL
        } else {
            BOOTSTRAP_SYNC_INTERVAL
        };
        if last_sync.is_some_and(|at| at.elapsed() < wait) {
            continue;
        }
        last_sync = Some(tokio::time::Instant::now());
        match service
            .sync_peer_seed(&cluster_id, &node_hex, gossip_addr, PEER_SEED_TTL)
            .await
        {
            Ok(peers) if !peers.is_empty() => fabric.discover_peers(peers).await,
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(error = %error, "fabric storage peer discovery tick failed");
            }
        }
    }
}
