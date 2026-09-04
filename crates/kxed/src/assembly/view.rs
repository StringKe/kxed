use super::{EventPlugin, PresencePlugin, RuntimeViewState};
use crate::plugin::{
    Plugin, PluginDependencies, PluginFuture, PluginLifecycle, PluginReadiness, PluginShutdown,
    PluginStart,
};
use crate::{
    compose_runtime, install_active_runtime, FabricState, MetricsRenderer, ReceiverRejectMetrics,
    RuntimeComponents, RuntimeSettings, TopicFanout,
};
use kxed_event::EventService;
use kxed_fabric::FabricHandle;
use kxed_presence::PresenceService;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

/// 与 mesh 发布 KV 的节奏一致：更快只会放大 gossip 噪声，更慢会让负载选路
/// 一直看着过期的深度。
const QUEUE_DEPTH_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) struct RuntimeViewPlugin {
    udp_idle_timeout: Duration,
    metrics: Option<MetricsRenderer>,
    readiness: PluginReadiness,
    lifecycle: PluginLifecycle,
    http_max_in_flight: usize,
    queue_depth_sampler: Option<JoinHandle<()>>,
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
            queue_depth_sampler: None,
        }
    }
}

/// `FabricHandle::set_queue_depth` 的唯一生产者：没有它，mesh 上每个进程的
/// queue_depth 恒为 0，`(depth, NodeId)` 选路退化成「最小 NodeId 通吃」。
async fn publish_queue_depth(fabric: FabricHandle, service: Arc<kxed_task::TaskService>) {
    let mut interval = tokio::time::interval(QUEUE_DEPTH_SAMPLE_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while fabric.is_running() {
        interval.tick().await;
        let depth = u32::try_from(service.queue_depth()).unwrap_or(u32::MAX);
        fabric.set_queue_depth(depth);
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
            if let Some(service) = task_service.as_ref() {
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
            if let Some(service) = task_service {
                self.queue_depth_sampler = Some(tokio::spawn(publish_queue_depth(
                    kernel.fabric.clone(),
                    service,
                )));
            }
            install_active_runtime(&runtime);
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(sampler) = self.queue_depth_sampler.take() {
                sampler.abort();
                let _ = sampler.await;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_fabric::{EchoHandler, FabricConfig, NodeCapabilities};
    use kxed_task::{
        InstanceTrigger, NormalTask, TaskContext, TaskFuture, TaskMode, TaskOptions, TaskService,
        TaskSettings, TaskSpec,
    };

    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    struct BlockedTask;

    impl TaskSpec for BlockedTask {
        type Output = ();
        type Error = String;
        const KIND: u16 = 64_001;
        const IDENTITY: &'static str = "kxed.view.blocked";
        const VERSION: u32 = 1;
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
    }

    impl NormalTask for BlockedTask {
        fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<(), String>> {
            Box::pin(std::future::pending())
        }
    }

    /// 没有这个采样器，mesh 上每个进程发布的 queue_depth 恒为 0，
    /// `(queue_depth, NodeId)` 选路退化成「最小 NodeId 通吃」。
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_sampler_publishes_the_local_task_queue_depth() {
        let mut config = FabricConfig::with_ephemeral_ports().expect("ephemeral config");
        config.capabilities = NodeCapabilities::ALL;
        let fabric = FabricHandle::boot(config, Arc::new(EchoHandler))
            .await
            .expect("boot fabric");
        assert_eq!(fabric.queue_depth(), 0);

        let mut settings = TaskSettings::default();
        settings.running_concurrency = 1;
        settings.graph_per_root_in_flight = 1;
        let service = Arc::new(TaskService::new(settings).expect("task service"));
        service.register_normal::<BlockedTask>().expect("register");
        for _ in 0..2 {
            service
                .submit(
                    BlockedTask,
                    InstanceTrigger::Now,
                    TaskOptions::new(64).expect("options"),
                )
                .await
                .expect("submit");
        }
        let sampler = tokio::spawn(publish_queue_depth(fabric.clone(), service.clone()));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while fabric.queue_depth() < 2 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "本机排队深度必须被发布到 Fabric"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        sampler.abort();
        let _ = sampler.await;
        let _ = service.as_ref().shutdown().await;
        fabric.shutdown().await;
    }
}
