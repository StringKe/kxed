use super::compose::{compose_runtime, RuntimeComponents, RuntimeSettings};
use super::config::DEFAULT_HTTP_MAX_IN_FLIGHT;
use super::types::{ReceiverRejectMetrics, Runtime};
use crate::map_reduce;
use crate::plugin::AppState;
use crate::protocol::http::MetricsRenderer;
use crate::{
    ConfigLoader, FabricHandle, HandlerSlot, InternalFabricConfig, PresenceRuntime, Result,
    TopicFanout,
};
use std::sync::Arc;
use std::time::Duration;

pub(crate) async fn boot_runtime(
    config: InternalFabricConfig,
    _task_concurrency: usize,
    udp_idle_timeout: Duration,
    metrics_override: Option<MetricsRenderer>,
) -> Result<Arc<Runtime>> {
    let handler_slot = Arc::new(HandlerSlot::new());
    let fabric = FabricHandle::boot(config, handler_slot.clone()).await?;
    let capabilities = fabric.capabilities();
    let presence = PresenceRuntime::new(fabric.clone());
    let topics = TopicFanout::new();
    let events = kxed_event::testing::empty_service(fabric.clone());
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
            map_reduce: map_reduce::MapReduceRuntime::new(Default::default()),
        },
        RuntimeSettings {
            plugin_state,
            plugin_readiness: None,
            plugin_lifecycle: None,
            udp_idle_timeout,
            metrics_override,
            http_max_in_flight: DEFAULT_HTTP_MAX_IN_FLIGHT,
        },
    );
    let view = crate::assembly::RuntimeViewState {
        runtime: runtime.clone(),
    };
    let router = crate::assembly::build_mailbox_router(&view).expect("build test mailbox");
    handler_slot.install(router).expect("install test mailbox");
    Ok(runtime)
}
