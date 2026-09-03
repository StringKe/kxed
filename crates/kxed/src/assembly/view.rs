use super::{EventPlugin, PresencePlugin, RuntimeViewState};
use crate::plugin::{
    Plugin, PluginDependencies, PluginFuture, PluginLifecycle, PluginReadiness, PluginStart,
};
use crate::{
    compose_runtime, install_active_runtime, FabricState, MetricsRenderer, ReceiverRejectMetrics,
    RuntimeComponents, RuntimeSettings, TopicFanout,
};
use kxed_event::EventService;
use kxed_presence::PresenceService;
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct RuntimeViewPlugin {
    udp_idle_timeout: Duration,
    metrics: Option<MetricsRenderer>,
    readiness: PluginReadiness,
    lifecycle: PluginLifecycle,
    http_max_in_flight: usize,
}

impl RuntimeViewPlugin {
    pub(crate) fn new(
        udp_idle_timeout: Duration,
        metrics: Option<MetricsRenderer>,
        readiness: PluginReadiness,
        lifecycle: PluginLifecycle,
        http_max_in_flight: usize,
    ) -> Self {
        Self {
            udp_idle_timeout,
            metrics,
            readiness,
            lifecycle,
            http_max_in_flight,
        }
    }
}

impl Plugin for RuntimeViewPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies
            .require::<PresencePlugin>()
            .require::<EventPlugin>()
            .after::<kxed_task::TaskPlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let kernel = ctx.state::<FabricState>()?;
            let presence = ctx.state::<PresenceService>()?;
            let events = ctx.state::<EventService>()?;
            let app_state = ctx.app_state();
            let topics = TopicFanout::new();
            let task_service = ctx.state::<kxed_task::TaskService>().ok();
            let mut map_settings = crate::map_reduce::MapReduceSettings::default();
            if let Some(service) = task_service {
                map_settings.partition_capacity = service.settings().graph_per_root_in_flight;
            }
            let runtime = compose_runtime(
                RuntimeComponents {
                    fabric: kernel.fabric.clone(),
                    capabilities: kernel.capabilities,
                    presence: presence.runtime().clone(),
                    topics,
                    events,
                    remote_task_rejects: Arc::new(ReceiverRejectMetrics::default()),
                    connection_push_rejects: Arc::new(ReceiverRejectMetrics::default()),
                    map_reduce: crate::map_reduce::MapReduceRuntime::new(map_settings),
                },
                RuntimeSettings {
                    plugin_state: app_state,
                    plugin_readiness: Some(self.readiness.clone()),
                    plugin_lifecycle: Some(self.lifecycle.clone()),
                    udp_idle_timeout: self.udp_idle_timeout,
                    metrics_override: self.metrics.clone(),
                    http_max_in_flight: self.http_max_in_flight,
                },
            );
            ctx.provide(RuntimeViewState {
                runtime: runtime.clone(),
            })?;
            ctx.provide(super::FabricTaskAdapter::new(kernel.fabric.clone()))?;
            install_active_runtime(&runtime);
            Ok(())
        })
    }
}
