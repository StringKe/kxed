pub(super) mod local;
mod network;
pub(super) mod shutdown;
pub(super) mod tasks;
pub(super) mod warnings;

use super::{
    accept_loop, gossip_ticks, mesh_loop, AcceptingCheck, DialBackoff, FabricHandle, FabricOwner,
    InboundWarnings, Inner, LocalMsg, MembershipProjection, PeakLiveNodes, PlacementProbeHandler,
    PlacementProbes,
};
use crate::fabric::ask_table::{AckTable, AskTable};
use crate::fabric::auth::FabricKeyring;
use crate::fabric::budget::{Budgeted, LeaseBudget};
use crate::fabric::config::{FabricConfigError, FabricMembershipBackend, FabricSettings};
use crate::fabric::discovery::PeerDiscovery;
#[cfg(test)]
use crate::fabric::discovery::SeedDiscovery;
use crate::fabric::inbound::InboundTracker;
use crate::fabric::membership::{MembershipBackend, MembershipTermination, StaticMembership};
use crate::fabric::metrics::Metrics;
use crate::fabric::session::PresenceTable;
use crate::fabric::types::{MailboxHandler, ASK_SLOTS, HANDSHAKE_SLOTS, LOCAL_MAILBOX_BYTES};
use crate::fabric::wire_shape::WireShapes;
use crate::fabric::TaskAdmissionGates;
use arc_swap::ArcSwap;
use flume::bounded;
use local::local_worker;
use network::{register_discoveries, spawn_chitchat_backend};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tasks::{
    advertised_with_actual_port, busy_ratio_monitor, deadline_wheel, register_required_task,
};
use tokio::net::TcpListener;
use tokio::sync::{watch, Mutex as TokioMutex, Notify, Semaphore};

pub(in crate::fabric::handle) struct BootOptions {
    pub(in crate::fabric::handle) allow_network: bool,
    pub(in crate::fabric::handle) accepting: AcceptingCheck,
    pub(in crate::fabric::handle) wire_shapes: WireShapes,
    pub(in crate::fabric::handle) seed_refresh_interval: Duration,
    pub(in crate::fabric::handle) extra_discoveries: Vec<Arc<dyn PeerDiscovery>>,
    pub(in crate::fabric::handle) custom_membership: Option<Arc<dyn MembershipBackend>>,
    pub(in crate::fabric::handle) custom_membership_termination: Option<MembershipTermination>,
    pub(in crate::fabric::handle) seed_discovery_override: Option<Arc<dyn PeerDiscovery>>,
}

pub(super) async fn boot_inner(
    config: FabricSettings,
    handler: Arc<dyn MailboxHandler>,
    allow_network: bool,
    accepting: AcceptingCheck,
) -> Result<FabricHandle, FabricConfigError> {
    boot_inner_with_shapes(
        config,
        handler,
        allow_network,
        accepting,
        WireShapes::default(),
    )
    .await
}

pub(super) async fn boot_inner_with_shapes(
    config: FabricSettings,
    handler: Arc<dyn MailboxHandler>,
    allow_network: bool,
    accepting: AcceptingCheck,
    wire_shapes: WireShapes,
) -> Result<FabricHandle, FabricConfigError> {
    let seed_refresh_interval = config.detector.gossip_interval;
    boot_with_options(
        config,
        handler,
        BootOptions {
            allow_network,
            accepting,
            wire_shapes,
            seed_refresh_interval,
            extra_discoveries: Vec::new(),
            custom_membership: None,
            custom_membership_termination: None,
            seed_discovery_override: None,
        },
    )
    .await
}

#[cfg(test)]
pub(super) async fn boot_inner_with_seed_lookup<Lookup, LookupFuture>(
    config: FabricSettings,
    handler: Arc<dyn MailboxHandler>,
    allow_network: bool,
    accepting: AcceptingCheck,
    seed_refresh_interval: Duration,
    seed_lookup: Lookup,
) -> Result<FabricHandle, FabricConfigError>
where
    Lookup: Fn(String) -> LookupFuture + Send + Sync + 'static,
    LookupFuture: Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static,
{
    let seed_discovery = (!config.seeds.is_empty()).then(|| {
        Arc::new(SeedDiscovery::with_lookup(
            config.seeds.clone(),
            seed_refresh_interval,
            seed_lookup,
        )) as Arc<dyn PeerDiscovery>
    });
    boot_with_options(
        config,
        handler,
        BootOptions {
            allow_network,
            accepting,
            wire_shapes: WireShapes::default(),
            seed_refresh_interval,
            extra_discoveries: Vec::new(),
            custom_membership: None,
            custom_membership_termination: None,
            seed_discovery_override: seed_discovery,
        },
    )
    .await
}

pub(in crate::fabric::handle) async fn boot_with_options(
    mut config: FabricSettings,
    handler: Arc<dyn MailboxHandler>,
    options: BootOptions,
) -> Result<FabricHandle, FabricConfigError> {
    config.validate_for_boot()?;
    let (local_tx, local_rx) =
        bounded::<Budgeted<LocalMsg>>(crate::fabric::types::LOCAL_MAILBOX_ITEMS);
    let metrics = Arc::new(Metrics::default());
    let fabric_keys = FabricKeyring::for_config(config.psk.as_ref());
    metrics.keys.set_accept_configured(fabric_keys.has_accept());
    let asks = Arc::new(AskTable::new(metrics.clone()));
    let acks = Arc::new(AckTable::new(metrics.clone()));
    let (membership_epoch_tx, _) = watch::channel(0);
    let placement_probes = Arc::new(PlacementProbes::default());
    // 放置探针是 Fabric 自己的控制面，必须在应用 handler 之前把它截下来。
    let handler: Arc<dyn MailboxHandler> = Arc::new(PlacementProbeHandler::new(
        placement_probes.clone(),
        handler,
    ));
    let inner = Arc::new(Inner {
        local_id: config.node_id,
        generation: config.generation,
        cluster_id: config.cluster_id.clone(),
        discovery_mode: config.discovery_mode,
        membership_backend: config.membership_backend,
        capabilities: config.capabilities,
        task_gates: AtomicU8::new(TaskAdmissionGates::OPEN.bits()),
        resident_hosting: AtomicBool::new(false),
        clustered: config.starts_clustered(),
        observed_peers: AtomicBool::new(false),
        quorum_undersized: AtomicBool::new(false),
        peak: PeakLiveNodes::new(),
        placement_quorum: usize::from(config.placement_quorum.max(1)),
        explicit_identity: config.explicit_identity,
        gossip_ticks: gossip_ticks(config.detector.gossip_interval),
        retire_timeout: config.retire_timeout,
        accepting: options.accepting,
        work_intake: OnceLock::new(),
        handler: handler.clone(),
        local_tx,
        local_budget: LeaseBudget::new(LOCAL_MAILBOX_BYTES),
        next_id: AtomicU64::new(1),
        asks: asks.clone(),
        acks: acks.clone(),
        ask_handlers: Arc::new(Semaphore::new(ASK_SLOTS)),
        local_ask_tasks: crate::fabric::executor::AskExecutor::default(),
        handshakes: Arc::new(Semaphore::new(HANDSHAKE_SLOTS)),
        inbound: InboundTracker::default(),
        sessions: Mutex::new(HashMap::new()),
        retired_sessions: Mutex::new(Vec::new()),
        departed_peers: Mutex::new(HashMap::new()),
        members: ArcSwap::from_pointee(MembershipProjection::empty()),
        routing_update: Mutex::new(()),
        next_session_route: AtomicU64::new(1),
        presence: PresenceTable::new(),
        placement_probes,
        metrics,
        queue_depth: AtomicU32::new(0),
        connection_count: AtomicU64::new(0),
        fabric_keys,
        wire_shapes: options.wire_shapes,
        closed: AtomicBool::new(false),
        shutdown_done: AtomicBool::new(false),
        shutdown_graceful: AtomicBool::new(false),
        over_capacity: AtomicBool::new(false),
        shutdown_lock: TokioMutex::new(()),
        task_failed: AtomicBool::new(false),
        task_failure_signal: watch::Sender::new(false),
        task_failure_count: AtomicU64::new(0),
        task_failures: Mutex::new(Vec::new()),
        close_notify: Notify::new(),
        membership: Mutex::new(None),
        membership_epoch: AtomicU64::new(0),
        membership_epoch_tx: Mutex::new(Some(membership_epoch_tx)),
        listener: Mutex::new(None),
        gossip_addr: Mutex::new(None),
        bound: OnceLock::new(),
        local_push: OnceLock::new(),
        user_fanout: super::delivery::user_fanout::UserFanout::new(),
        dialing: Mutex::new(HashSet::new()),
        dial_backoff: DialBackoff::default(),
        inbound_warnings: InboundWarnings::default(),
        cluster_consistent: Default::default(),
        #[cfg(test)]
        accepted_connections: AtomicU64::new(0),
        #[cfg(test)]
        dial_attempts: AtomicU64::new(0),
        #[cfg(test)]
        seed_refresh_ticks: AtomicU64::new(0),
        next_task: AtomicU64::new(1),
        tasks: Mutex::new(HashMap::new()),
    });
    let handle = FabricHandle {
        inner: inner.clone(),
        _owner: Some(Arc::new(FabricOwner {
            inner: Arc::downgrade(&inner),
        })),
    };
    let task_handle = handle.detached();

    if !options.allow_network {
        register_required_task(
            &inner,
            "local-mailbox",
            local_worker(task_handle.clone(), local_rx),
        )?;
        register_required_task(
            &inner,
            "deadline-wheel",
            deadline_wheel(task_handle.clone()),
        )?;
        register_required_task(
            &inner,
            "busy-ratio",
            busy_ratio_monitor(task_handle.clone()),
        )?;
        tracing::info!(capabilities = %config.capabilities, "fabric running local-only");
        return Ok(handle);
    }

    let listener = TcpListener::bind(config.cluster_bind).await?;
    let actual_cluster = listener.local_addr()?;
    config.cluster_advertise =
        advertised_with_actual_port(config.cluster_advertise, actual_cluster);
    *inner.listener.lock() = Some(config.cluster_advertise);

    let (membership, membership_termination, bound_gossip): (
        Arc<dyn MembershipBackend>,
        Option<MembershipTermination>,
        Option<SocketAddr>,
    ) = if let Some(custom) = options.custom_membership {
        (custom, options.custom_membership_termination, None)
    } else {
        match config.membership_backend {
            FabricMembershipBackend::Chitchat => {
                let (m, term, gossip_listen) = spawn_chitchat_backend(&config, &handle).await?;
                config.gossip_advertise =
                    advertised_with_actual_port(config.gossip_advertise, gossip_listen);
                config.gossip_bind = gossip_listen;
                *inner.gossip_addr.lock() = Some(config.gossip_advertise);
                (Arc::new(m), Some(term), Some(gossip_listen))
            }
            FabricMembershipBackend::Static => {
                let m = StaticMembership::from_settings(&config);
                (Arc::new(m), None, None)
            }
        }
    };

    let _ = inner.bound.set((actual_cluster, bound_gossip));
    *inner.membership.lock() = Some(membership.clone());

    tracing::info!(
        capabilities = %config.capabilities,
        backend = membership.name(),
        fabric = %config.cluster_advertise,
        gossip = ?bound_gossip.map(|_| config.gossip_advertise),
        "fabric network ready"
    );
    register_required_task(
        &inner,
        "local-mailbox",
        local_worker(task_handle.clone(), local_rx),
    )?;
    register_required_task(
        &inner,
        "deadline-wheel",
        deadline_wheel(task_handle.clone()),
    )?;
    register_required_task(
        &inner,
        "busy-ratio",
        busy_ratio_monitor(task_handle.clone()),
    )?;
    if let Some(membership_termination) = membership_termination {
        register_required_task(&inner, "membership", async move {
            if let Err(error) = membership_termination.await {
                tracing::error!(error = %error, "fabric membership task terminated");
            }
        })?;
    }
    register_required_task(
        &inner,
        "accept-loop",
        accept_loop(task_handle.clone(), listener),
    )?;
    register_required_task(
        &inner,
        "mesh-loop",
        mesh_loop(task_handle.clone(), membership),
    )?;

    register_discoveries(
        &inner,
        &task_handle,
        &config,
        bound_gossip,
        options.seed_refresh_interval,
        options.seed_discovery_override,
        options.extra_discoveries,
    )?;
    Ok(handle)
}
