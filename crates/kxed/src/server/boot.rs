use super::compose::{compose_runtime, RuntimeComponents, RuntimeSettings};
use super::config::TransportLimits;
use super::types::{ReceiverRejectMetrics, Runtime};
use crate::mailbox::HandlerSlot;
use crate::plugin::AppState;
use crate::protocol::http::MetricsRenderer;
use crate::topic::{TopicFanout, TOPIC_MEMBERSHIPS_PER_CONNECTION};
use crate::Result;
use kxed_core::ConfigLoader;
use kxed_runtime::fabric::{FabricHandle, FabricSettings as InternalFabricConfig};
use kxed_runtime::presence::PresenceRuntime;
use std::sync::Arc;
use std::time::Duration;

pub(crate) async fn boot_runtime(
    config: InternalFabricConfig,
    _task_concurrency: usize,
    udp_idle_timeout: Duration,
    metrics_override: Option<MetricsRenderer>,
) -> Result<Arc<Runtime>> {
    let transport = TransportLimits {
        udp_idle_timeout,
        ..TransportLimits::default()
    };
    boot_runtime_with(config, transport, metrics_override).await
}

pub(crate) async fn boot_runtime_with(
    config: InternalFabricConfig,
    transport: TransportLimits,
    metrics_override: Option<MetricsRenderer>,
) -> Result<Arc<Runtime>> {
    let handler_slot = Arc::new(HandlerSlot::new());
    let fabric = FabricHandle::boot(config, handler_slot.clone()).await?;
    let capabilities = fabric.capabilities();
    let presence = PresenceRuntime::new(fabric.clone())?;
    let topics = TopicFanout::new(transport.connections_max * TOPIC_MEMBERSHIPS_PER_CONNECTION);
    let events = kxed_runtime::event::testing::empty_service(fabric.clone());
    let remote_task_rejects = Arc::new(ReceiverRejectMetrics::default());
    let connection_push_rejects = Arc::new(ReceiverRejectMetrics::default());
    let plugin_state = AppState::with_framework_state(ConfigLoader::testing().load()?)?;
    let runtime = compose_runtime(
        RuntimeComponents {
            fabric,
            capabilities,
            presence,
            topics,
            events,
            remote_task_rejects,
            connection_push_rejects,
            retiring: Default::default(),
        },
        RuntimeSettings {
            plugin_state,
            plugin_readiness: None,
            plugin_lifecycle: None,
            metrics_override,
            transport,
            app_version: Arc::from(super::metrics::build_info::UNKNOWN_VERSION),
            app_revision: Arc::from(super::metrics::build_info::resolve_app_revision(None)),
        },
    );
    let view = crate::assembly::RuntimeViewState::serving(runtime.clone());
    let router = crate::assembly::build_mailbox_router(&view).expect("build test mailbox");
    handler_slot.install(router).expect("install test mailbox");
    Ok(runtime)
}
