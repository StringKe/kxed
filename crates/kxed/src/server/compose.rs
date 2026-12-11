use super::admission::{
    ConnectionAdmissionRejects, HTTP_OPERATIONS_CAPACITY, HTTP_SCRAPE_CAPACITY,
};
use super::config::TransportLimits;
use super::metrics::http::HttpRequestAdmissionRejects;
use super::request_id::RequestIdPrefix;
use super::source_quota::SourceQuota;
use super::types::{ChildTaskRegistry, ReceiverRejectMetrics, Runtime, RuntimeTask};
use super::udp::bindings::UdpBindingRegistry;
use crate::outbound::PROCESS_OUTBOUND_BYTE_CAPACITY;
use crate::plugin::{AppState, PluginLifecycle, PluginReadiness};
use crate::protocol::http::MetricsRenderer;
use crate::topic::TopicFanout;
use kxed_runtime::event::EventService;
use kxed_runtime::fabric::{FabricHandle, ProcessCapabilities};
use kxed_runtime::presence::PresenceRuntime;
use kxed_utils::log_gate::{KeyedLogWindow, LogWindow};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// HTTP 5xx 与 handler 超时的 warn 每个窗口一条，其余只计入 suppressed。
const HTTP_LOG_WINDOW: Duration = Duration::from_secs(10);

pub(crate) struct RuntimeComponents {
    pub(crate) fabric: FabricHandle,
    pub(crate) capabilities: ProcessCapabilities,
    pub(crate) presence: Arc<PresenceRuntime>,
    pub(crate) topics: TopicFanout,
    pub(crate) events: Arc<EventService>,
    pub(crate) remote_task_rejects: Arc<ReceiverRejectMetrics>,
    pub(crate) connection_push_rejects: Arc<ReceiverRejectMetrics>,
    pub(crate) retiring: Arc<AtomicBool>,
}

pub(crate) struct RuntimeSettings {
    pub(crate) plugin_state: AppState,
    pub(crate) plugin_readiness: Option<PluginReadiness>,
    pub(crate) plugin_lifecycle: Option<PluginLifecycle>,
    pub(crate) metrics_override: Option<MetricsRenderer>,
    pub(crate) transport: TransportLimits,
    pub(crate) app_version: Arc<str>,
    pub(crate) app_revision: Arc<str>,
}

pub(crate) fn compose_runtime(parts: RuntimeComponents, settings: RuntimeSettings) -> Arc<Runtime> {
    let (shutdown_tx, _) = watch::channel(false);
    // 埋点在 plugin init 和 handler 里随时发生，recorder 必须先于 runtime 可见就位。
    let upkeep = super::metrics::recorder::spawn_upkeep(shutdown_tx.subscribe());
    let placement_readiness = Arc::new(super::placement::PlacementReadiness::new());
    let placement_sampler = super::placement::spawn_placement_sampler(
        placement_readiness.clone(),
        parts.fabric.clone(),
        settings.plugin_state.clone(),
        shutdown_tx.subscribe(),
    );
    let tasks = upkeep
        .into_iter()
        .chain(std::iter::once(placement_sampler))
        .map(RuntimeTask::Plain)
        .collect();
    let limits = settings.transport;
    let request_ids =
        RequestIdPrefix::new(parts.fabric.local_id().0, parts.fabric.local_generation());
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
        retiring: parts.retiring,
        operational: AtomicBool::new(true),
        connection_capacity: limits.connections_max,
        connection_slots: Arc::new(tokio::sync::Semaphore::new(limits.connections_max)),
        source_quota: SourceQuota::new(
            limits.connections_per_source,
            limits.exempt_sources.clone(),
        ),
        connection_admission_rejects: ConnectionAdmissionRejects::default(),
        http_request_slots: Arc::new(tokio::sync::Semaphore::new(limits.http_max_in_flight)),
        http_request_admission_rejects: HttpRequestAdmissionRejects::default(),
        http_responses: Default::default(),
        http_request_abandons: Default::default(),
        shutdown_metrics: Default::default(),
        version_skew: Default::default(),
        http_handler_timeouts: Default::default(),
        http_latency: Default::default(),
        http_error_log: KeyedLogWindow::new(HTTP_LOG_WINDOW),
        http_timeout_log: LogWindow::new(HTTP_LOG_WINDOW),
        request_ids,
        app_version: settings.app_version,
        app_revision: settings.app_revision,
        http_operations_slots: Arc::new(tokio::sync::Semaphore::new(HTTP_OPERATIONS_CAPACITY)),
        http_scrape_slots: Arc::new(tokio::sync::Semaphore::new(HTTP_SCRAPE_CAPACITY)),
        http_operations_admission_rejects: HttpRequestAdmissionRejects::default(),
        process_outbound_bytes: Arc::new(tokio::sync::Semaphore::new(
            PROCESS_OUTBOUND_BYTE_CAPACITY,
        )),
        http_body_bytes: Arc::new(crate::protocol::http::BodyBudget::new(
            limits
                .http_max_in_flight_body_bytes
                .div_ceil(super::config::HTTP_BODY_BUDGET_UNIT) as u64,
        )),
        topics: parts.topics,
        events: parts.events,
        http_connections: tokio_util::task::TaskTracker::new(),
        http_lingers: tokio_util::task::TaskTracker::new(),
        http_after_response: tokio_util::task::TaskTracker::new(),
        http_connection_cancel: tokio_util::sync::CancellationToken::new(),
        shutdown_tx,
        #[cfg(test)]
        shutdown_started: AtomicBool::new(false),
        tasks: Mutex::new(tasks),
        task_errors: Mutex::new(Vec::new()),
        connections: Mutex::new(HashMap::new()),
        connection_counts: super::connection_count::ConnectionCounts::new(),
        child_tasks: Mutex::new(ChildTaskRegistry::new()),
        completed_child_tasks: std::sync::atomic::AtomicUsize::new(0),
        next_child_task: std::sync::atomic::AtomicU64::new(1),
        udp_bindings: UdpBindingRegistry::new(limits.udp_max_bindings),
        udp_out: parking_lot::RwLock::new(Vec::new()),
        udp_reply_amplification: std::sync::atomic::AtomicU64::new(0),
        metrics_override: settings.metrics_override,
        remote_task_rejects: parts.remote_task_rejects,
        connection_push_rejects: parts.connection_push_rejects,
        udp_inbound: super::UdpInboundStats::default(),
        handler_panic: std::sync::atomic::AtomicU64::new(0),
        limits,
    })
}
