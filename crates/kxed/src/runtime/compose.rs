use super::admission::{
    ConnectionAdmissionRejects, HttpRequestAdmissionRejects, CONNECTION_CAPACITY,
    HTTP_OPERATIONS_CAPACITY, HTTP_SCRAPE_CAPACITY,
};
use super::types::{ChildTaskRegistry, ReceiverRejectMetrics, Runtime, RuntimeTask};
use super::udp::bindings::UdpBindingRegistry;
use crate::plugin::{AppState, PluginLifecycle, PluginReadiness};
use crate::protocol::http::MetricsRenderer;
use crate::{
    EventService, FabricHandle, NodeCapabilities, PresenceRuntime, TopicFanout,
    PROCESS_OUTBOUND_BYTE_CAPACITY,
};
use arc_swap::ArcSwapOption;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

pub(crate) struct RuntimeComponents {
    pub(crate) fabric: FabricHandle,
    pub(crate) capabilities: NodeCapabilities,
    pub(crate) presence: Arc<PresenceRuntime>,
    pub(crate) topics: TopicFanout,
    pub(crate) events: Arc<EventService>,
    pub(crate) remote_task_rejects: Arc<ReceiverRejectMetrics>,
    pub(crate) connection_push_rejects: Arc<ReceiverRejectMetrics>,
}

pub(crate) struct RuntimeSettings {
    pub(crate) plugin_state: AppState,
    pub(crate) plugin_readiness: Option<PluginReadiness>,
    pub(crate) plugin_lifecycle: Option<PluginLifecycle>,
    pub(crate) udp_idle_timeout: Duration,
    pub(crate) metrics_override: Option<MetricsRenderer>,
    pub(crate) http_max_in_flight: usize,
    pub(crate) http_timeouts: super::http_connections::HttpTimeouts,
}

pub(crate) fn compose_runtime(parts: RuntimeComponents, settings: RuntimeSettings) -> Arc<Runtime> {
    let (shutdown_tx, _) = watch::channel(false);
    // 埋点在 plugin init 和 handler 里随时发生，recorder 必须先于 runtime 可见就位。
    let upkeep = super::metrics::recorder::spawn_upkeep(shutdown_tx.subscribe());
    let placement_readiness = Arc::new(super::placement::PlacementReadiness::new());
    let placement_sampler = super::placement::spawn_placement_sampler(
        placement_readiness.clone(),
        parts.fabric.clone(),
        shutdown_tx.subscribe(),
    );
    let tasks = upkeep
        .into_iter()
        .chain(std::iter::once(placement_sampler))
        .map(RuntimeTask::Plain)
        .collect();
    Arc::new(Runtime {
        plugin_state: settings.plugin_state,
        plugin_readiness: settings.plugin_readiness,
        plugin_lifecycle: settings.plugin_lifecycle,
        fabric: parts.fabric,
        dispatch_load: Arc::new(crate::mailbox::DispatchLoad::default()),
        placement_readiness,
        capabilities: parts.capabilities,
        presence: parts.presence,
        ready: Arc::new(AtomicBool::new(false)),
        operational: AtomicBool::new(true),
        connection_slots: Arc::new(tokio::sync::Semaphore::new(CONNECTION_CAPACITY)),
        connection_admission_rejects: ConnectionAdmissionRejects::default(),
        http_request_slots: Arc::new(tokio::sync::Semaphore::new(settings.http_max_in_flight)),
        http_max_in_flight: settings.http_max_in_flight,
        http_timeouts: settings.http_timeouts,
        http_request_admission_rejects: HttpRequestAdmissionRejects::default(),
        http_responses: Default::default(),
        http_abandoned: Default::default(),
        http_operations_slots: Arc::new(tokio::sync::Semaphore::new(HTTP_OPERATIONS_CAPACITY)),
        http_scrape_slots: Arc::new(tokio::sync::Semaphore::new(HTTP_SCRAPE_CAPACITY)),
        http_operations_admission_rejects: HttpRequestAdmissionRejects::default(),
        process_outbound_bytes: Arc::new(tokio::sync::Semaphore::new(
            PROCESS_OUTBOUND_BYTE_CAPACITY,
        )),
        topics: parts.topics,
        events: parts.events,
        http_connections: tokio_util::task::TaskTracker::new(),
        http_lingers: tokio_util::task::TaskTracker::new(),
        http_connection_cancel: tokio_util::sync::CancellationToken::new(),
        shutdown_tx,
        #[cfg(test)]
        shutdown_started: AtomicBool::new(false),
        tasks: Mutex::new(tasks),
        task_errors: Mutex::new(Vec::new()),
        connections: Mutex::new(HashMap::new()),
        connection_count: std::sync::atomic::AtomicU64::new(0),
        connection_count_publishing: AtomicBool::new(false),
        child_tasks: Mutex::new(ChildTaskRegistry::new()),
        completed_child_tasks: std::sync::atomic::AtomicUsize::new(0),
        next_child_task: std::sync::atomic::AtomicU64::new(1),
        udp_bindings: UdpBindingRegistry::new(),
        udp_out: ArcSwapOption::empty(),
        udp_idle_timeout: settings.udp_idle_timeout,
        metrics_override: settings.metrics_override,
        remote_task_rejects: parts.remote_task_rejects,
        connection_push_rejects: parts.connection_push_rejects,
        udp_inbound: super::UdpInboundStats::default(),
        handler_panic: std::sync::atomic::AtomicU64::new(0),
    })
}
