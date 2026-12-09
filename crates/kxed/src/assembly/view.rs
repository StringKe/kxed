use super::{EventPlugin, PresencePlugin, RuntimeViewState};
use crate::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginLifecycle, PluginReadiness, PluginResult,
    PluginRun, PluginStopToken,
};
use crate::protocol::http::MetricsRenderer;
use crate::server::{
    compose_runtime, FabricState, ReceiverRejectMetrics, RuntimeComponents, RuntimeSettings,
    TransportLimits,
};
use crate::topic::{TopicFanout, TOPIC_MEMBERSHIPS_PER_CONNECTION};
use kxed_runtime::event::EventService;
use kxed_runtime::fabric::FabricHandle;
use kxed_runtime::presence::PresenceService;
use std::sync::Arc;
use std::time::Duration;

/// 与 mesh 发布 KV 的节奏一致：更快只会放大 gossip 噪声，更慢会让负载选路一直看着过期的深度。
const QUEUE_DEPTH_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) struct RuntimeViewPlugin {
    metrics: Option<MetricsRenderer>,
    readiness: PluginReadiness,
    lifecycle: PluginLifecycle,
    transport: TransportLimits,
    app_version: Arc<str>,
}

impl RuntimeViewPlugin {
    pub(crate) fn new(
        metrics: Option<MetricsRenderer>,
        readiness: PluginReadiness,
        lifecycle: PluginLifecycle,
        transport: TransportLimits,
        app_version: Arc<str>,
    ) -> Self {
        Self {
            metrics,
            readiness,
            lifecycle,
            transport,
            app_version,
        }
    }
}

/// `FabricHandle::set_queue_depth` 的唯一生产者：没有它，mesh 上每个进程的 queue_depth 恒为 0，`(depth, NodeId)` 选路退化成「最小 NodeId 通吃」。
async fn publish_queue_depth(
    fabric: FabricHandle,
    service: Arc<kxed_runtime::task::TaskService>,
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
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require::<PresencePlugin>()
            .require::<EventPlugin>()
            .after::<kxed_runtime::task::TaskPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let kernel = ctx.require_state::<FabricState>()?;
        let presence = ctx.require_state::<PresenceService>()?;
        let events = ctx.require_state::<EventService>()?;
        let app_state = ctx.app_state();
        // 进程里第一次安装 metrics recorder 要校准时钟源，同步耗时约 200ms；
        // 放到阻塞线程，`compose_runtime` 再取时已经就位，不占住 runtime 的工作线程。
        tokio::task::spawn_blocking(|| crate::server::metrics::recorder::install().is_some())
            .await
            .map_err(|error| PluginError::message(error.to_string()))?;
        let topics =
            TopicFanout::new(self.transport.connections_max * TOPIC_MEMBERSHIPS_PER_CONNECTION);
        let task_service = ctx.require_state::<kxed_runtime::task::TaskService>().ok();
        let runtime = compose_runtime(
            RuntimeComponents {
                fabric: kernel.fabric.clone(),
                capabilities: kernel.capabilities,
                presence: presence.runtime().clone(),
                topics,
                events,
                remote_task_rejects: Arc::new(ReceiverRejectMetrics::default()),
                connection_push_rejects: Arc::new(ReceiverRejectMetrics::default()),
                retiring: kernel.retiring.clone(),
            },
            RuntimeSettings {
                plugin_state: app_state,
                plugin_readiness: Some(self.readiness.clone()),
                plugin_lifecycle: Some(self.lifecycle.clone()),
                metrics_override: self.metrics.clone(),
                transport: self.transport.clone(),
                app_version: self.app_version.clone(),
            },
        );
        ctx.provide(RuntimeViewState {
            runtime: runtime.clone(),
            command_process: kxed_core::command::CommandProcess::is_active(&ctx.app_state()),
        })?;
        // 注册低 rank 的 ApplicationHooks 槽位，使 Host 分发卡在 Security 之内、插件默认路由 merge_main 之外；无 Host 路由时零开销透传。
        let host_dispatch = crate::protocol::HostDispatchSlot::default();
        ctx.provide(host_dispatch.clone())?;
        ctx.http_transform(
            kxed_core::plugin::HttpStage::ApplicationHooks,
            move |graphs| match host_dispatch.take() {
                Some(dispatch) => graphs.map_main(|main| dispatch.wrap(main)),
                None => graphs,
            },
        )?;
        if let Some(service) = task_service {
            if !kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
                if kernel.fabric.discovery_mode()
                    == kxed_runtime::fabric::FabricDiscoveryMode::Storage
                {
                    super::peer_discovery::spawn(&ctx, kernel.fabric.clone(), service.clone())?;
                }
                ctx.spawn(
                    "durable-dead-letter-scan",
                    kxed_runtime::event::durable::startup_scan::run(
                        service.clone(),
                        ctx.stop_token(),
                    ),
                )?;
            }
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::PluginStopSignal;
    use kxed_runtime::fabric::{EchoHandler, FabricSettings, ProcessCapabilities};
    use kxed_runtime::task::{
        AppCtxTasks as _, NormalTask, TaskCtx, TaskMode, TaskService, TaskSettings, TaskSpec,
    };

    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    struct BlockedTask;

    impl TaskSpec for BlockedTask {
        type Output = ();
        type Error = String;
        const KEY: u64 = 64_001;
        const NAME: &'static str = "kxed.view.blocked";
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
    }

    impl NormalTask for BlockedTask {
        async fn run(self, _context: &TaskCtx) -> Result<(), String> {
            std::future::pending().await
        }
    }

    /// 没有这个采样器，mesh 上每个进程发布的 queue_depth 恒为 0，`(queue_depth, NodeId)` 选路退化成「最小 NodeId 通吃」。
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_sampler_publishes_the_local_task_queue_depth() {
        let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
        config.capabilities = ProcessCapabilities::ALL;
        let fabric = FabricHandle::boot(config, Arc::new(EchoHandler))
            .await
            .expect("boot fabric");
        assert_eq!(fabric.queue_depth(), 0);

        let mut settings = TaskSettings::default();
        settings.concurrency = 1;
        settings.map_per_root_in_flight = 1;
        let service = TaskService::new(settings).expect("task service");
        service.register_normal::<BlockedTask>().expect("register");
        let state = crate::plugin::AppState::with_framework_state(service).expect("app state");
        let app = crate::AppCtx::new(state);
        let service = app.state::<TaskService>().expect("task service");
        for _ in 0..2 {
            app.submit(BlockedTask).await.expect("submit");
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

        let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
        while fabric.queue_depth() < 3 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "Task 和 dispatch 的负载必须被发布到 Fabric"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        signal.cancel();
        let finished = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, sampler)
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
