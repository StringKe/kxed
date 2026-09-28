use super::{EventPlugin, PresencePlugin, RuntimeViewState};
use crate::plugin::{
    Plugin, PluginDependencies, PluginFuture, PluginLifecycle, PluginReadiness, PluginResult,
    PluginStart, PluginStopToken,
};
use crate::{
    compose_runtime, install_active_runtime, FabricState, HttpTimeouts, MetricsRenderer,
    ReceiverRejectMetrics, RuntimeComponents, RuntimeSettings, TopicFanout,
};
use kxed_event::EventService;
use kxed_fabric::FabricHandle;
use kxed_presence::PresenceService;
use std::sync::Arc;
use std::time::Duration;

/// 与 mesh 发布 KV 的节奏一致：更快只会放大 gossip 噪声，更慢会让负载选路
/// 一直看着过期的深度。
const QUEUE_DEPTH_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) struct RuntimeViewPlugin {
    udp_idle_timeout: Duration,
    metrics: Option<MetricsRenderer>,
    readiness: PluginReadiness,
    lifecycle: PluginLifecycle,
    http_max_in_flight: usize,
    http_timeouts: HttpTimeouts,
}

impl RuntimeViewPlugin {
    pub(crate) fn new(
        udp_idle_timeout: Duration,
        metrics: Option<MetricsRenderer>,
        readiness: PluginReadiness,
        lifecycle: PluginLifecycle,
        http_max_in_flight: usize,
        http_timeouts: HttpTimeouts,
    ) -> Self {
        Self {
            udp_idle_timeout,
            metrics,
            readiness,
            lifecycle,
            http_max_in_flight,
            http_timeouts,
        }
    }
}

/// `FabricHandle::set_queue_depth` 的唯一生产者：没有它，mesh 上每个进程的
/// queue_depth 恒为 0，`(depth, NodeId)` 选路退化成「最小 NodeId 通吃」。
async fn publish_queue_depth(
    fabric: FabricHandle,
    service: Arc<kxed_task::TaskService>,
    dispatch: Arc<crate::mailbox::DispatchLoad>,
    stop: PluginStopToken,
) -> PluginResult {
    let mut interval = tokio::time::interval(QUEUE_DEPTH_SAMPLE_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        // 只认 stop token：提前按 fabric.is_running() 退出会被 TaskGroup 判成「plugin drain 之前就结束」的失败。
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(()),
            _ = interval.tick() => {}
        }
        let depth = u32::try_from(service.queue_depth()).unwrap_or(u32::MAX);
        fabric.set_queue_depth(dispatch.publish_task_depth(depth));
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
            let runtime = compose_runtime(
                RuntimeComponents {
                    fabric: kernel.fabric.clone(),
                    capabilities: kernel.capabilities,
                    presence: presence.runtime().clone(),
                    topics,
                    events,
                    remote_task_rejects: Arc::new(ReceiverRejectMetrics::default()),
                    connection_push_rejects: Arc::new(ReceiverRejectMetrics::default()),
                },
                RuntimeSettings {
                    plugin_state: app_state,
                    plugin_readiness: Some(self.readiness.clone()),
                    plugin_lifecycle: Some(self.lifecycle.clone()),
                    udp_idle_timeout: self.udp_idle_timeout,
                    metrics_override: self.metrics.clone(),
                    http_max_in_flight: self.http_max_in_flight,
                    http_timeouts: self.http_timeouts,
                },
            );
            ctx.provide(RuntimeViewState {
                runtime: runtime.clone(),
            })?;
            if let Some(service) = task_service {
                let stop = ctx.stop_token();
                ctx.spawn(
                    "queue-depth-sampler",
                    publish_queue_depth(
                        kernel.fabric.clone(),
                        service,
                        runtime.dispatch_load.clone(),
                        stop,
                    ),
                )?;
            }
            install_active_runtime(&runtime);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::PluginStopSignal;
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
        let (signal, stop) = PluginStopSignal::new();
        let dispatch = Arc::new(crate::mailbox::DispatchLoad::default());
        let active = dispatch.enter();
        let sampler = tokio::spawn(publish_queue_depth(
            fabric.clone(),
            service.clone(),
            dispatch,
            stop,
        ));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while fabric.queue_depth() < 3 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "Task 和 dispatch 的负载必须被发布到 Fabric"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        signal.cancel();
        let finished = tokio::time::timeout(Duration::from_secs(5), sampler)
            .await
            .expect("sampler stops on the plugin stop token")
            .expect("sampler task joins");
        // 正常停机必须是 Ok：TaskGroup 会把提前返回的 Err 记成 plugin 失败并写进退出错误。
        assert!(finished.is_ok());
        drop(active);

        let _ = service.as_ref().shutdown().await;
        fabric.shutdown().await;
    }
}
