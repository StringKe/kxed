use super::types::Runtime;
use crate::mailbox::HandlerSlot;
use crate::plugin::{PluginManager, PluginReadiness, PluginResult};
use crate::Result;
use kxed_runtime::fabric::{
    FabricHandle, FabricSettings as InternalFabricConfig, MembershipBackend, MembershipTermination,
    PeerDiscovery,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fabric final shutdown 在 plugin 窗口之后的独立窗口。
pub(crate) const FABRIC_SHUTDOWN_DEADLINE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct FabricKernelOptions {
    pub(crate) discoveries: Vec<Arc<dyn PeerDiscovery>>,
    pub(crate) membership: Option<Arc<dyn MembershipBackend>>,
    pub(crate) membership_termination: Option<MembershipTermination>,
}

#[derive(Clone)]
pub(crate) struct FabricState {
    pub(crate) fabric: FabricHandle,
    pub(crate) handler: Arc<HandlerSlot>,
    pub(crate) capabilities: kxed_core::ProcessCapabilities,
    /// SIGTERM 后的摘流段：readyz 先变 503、本机退出新 dispatch 候选，业务准入仍开放。
    pub(crate) retiring: Arc<AtomicBool>,
}

pub(crate) struct FabricKernel {
    state: FabricState,
    stopped: bool,
}

impl FabricKernel {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn boot(
        config: InternalFabricConfig,
        readiness: PluginReadiness,
    ) -> Result<Self> {
        Self::boot_with_options(config, readiness, FabricKernelOptions::default()).await
    }

    pub(crate) async fn boot_with_options(
        config: InternalFabricConfig,
        readiness: PluginReadiness,
        options: FabricKernelOptions,
    ) -> Result<Self> {
        let handler = Arc::new(HandlerSlot::new());
        let admission = readiness.clone();
        let mut builder = FabricHandle::builder(config, handler.clone())
            .accepting(move || admission.is_ready())
            .wire_shapes(super::wire_shapes::declared());
        for discovery in options.discoveries {
            builder = builder.with_discovery_arc(discovery);
        }
        if let Some(membership) = options.membership {
            builder = match options.membership_termination {
                Some(termination) => {
                    builder.with_membership_and_termination(membership, termination)
                }
                None => builder.with_membership_arc(membership),
            };
        }
        let fabric = builder.boot().await?;
        // 摘流段开始或 begin_shutdown 翻 draining 的同一刻，本机退出新 dispatch 与 Task 执行候选并经 gossip 通告；
        // accepting 仍留到 drain 结束，Resident 放置与已接纳工作不受影响。
        let retiring = Arc::new(AtomicBool::new(false));
        let intake = retiring.clone();
        fabric.set_work_intake(move || !readiness.is_draining() && !intake.load(Ordering::Acquire));
        let state = FabricState {
            capabilities: fabric.capabilities(),
            fabric,
            handler,
            retiring,
        };
        Ok(Self {
            state,
            stopped: false,
        })
    }

    pub(crate) fn state(&self) -> FabricState {
        self.state.clone()
    }

    pub(crate) async fn shutdown_by(
        &mut self,
        deadline: Instant,
    ) -> std::result::Result<(), String> {
        self.state.fabric.begin_shutdown();
        self.state.handler.close();
        let stopped_gracefully = self.state.fabric.shutdown_by(deadline).await;
        let failures = self.state.fabric.task_failures();
        self.stopped = true;
        if stopped_gracefully && failures.is_empty() {
            return Ok(());
        }
        let mut errors = Vec::with_capacity(failures.len() + 1);
        if !stopped_gracefully {
            errors.push("Fabric shutdown exceeded the application deadline".to_string());
        }
        errors.extend(
            failures
                .into_iter()
                .map(|failure| format!("Fabric task failed: {failure}")),
        );
        Err(errors.join("; "))
    }
}

impl Drop for FabricKernel {
    fn drop(&mut self) {
        if !self.stopped {
            self.state.handler.close();
            self.state.fabric.emergency_stop();
        }
    }
}

pub(crate) struct RuntimeOwner {
    plugins: Option<PluginManager>,
    kernel: Option<FabricKernel>,
}

impl RuntimeOwner {
    pub(crate) fn new(plugins: PluginManager, kernel: FabricKernel) -> Self {
        Self {
            plugins: Some(plugins),
            kernel: Some(kernel),
        }
    }

    pub(crate) fn plugins(&self) -> &PluginManager {
        self.plugins.as_ref().expect("plugin owner is available")
    }

    pub(crate) fn plugins_mut(&mut self) -> &mut PluginManager {
        self.plugins.as_mut().expect("plugin owner is available")
    }

    pub(crate) fn provide_kernel_state(&mut self) -> PluginResult {
        let state = self
            .kernel
            .as_ref()
            .expect("Fabric kernel owner is available")
            .state();
        self.plugins_mut()
            .provide_framework_state(state.fabric.clone())?;
        self.plugins_mut().provide_framework_state(state)
    }

    pub(crate) fn begin_shutdown(&mut self) {
        if let Some(plugins) = &self.plugins {
            plugins.begin_shutdown();
        }
    }

    pub(crate) fn disarm_drop_spawn(&mut self) {
        if let Some(plugins) = &mut self.plugins {
            plugins.disarm_drop_spawn();
        }
    }

    pub(crate) async fn shutdown(mut self, runtime: Arc<Runtime>) -> Result<()> {
        // APP_SLOT 保证进程内同时只有一个 App 占用 Fabric 的固定端口（显式 bind 或配置了 seeds 时），必须持到 kernel 真正停机之后；
        // PluginManager 自己的释放点在 shutdown_nodes 之后，那时 listener 还在关闭中。
        let _app_guard = self.plugins_mut().take_app_guard();
        let plugin_result = self.plugins_mut().shutdown().await;
        runtime.end_operations();
        let kernel_result = self.stop_kernel().await;
        combine_shutdown(plugin_result, kernel_result)
    }

    /// 启动失败或被中止时的收尾：已启动 plugin 走有界 drain/shutdown（回滚过的是 no-op），kernel 发出 Departing 并关闭监听之后才释放 APP_SLOT。
    pub(crate) async fn abandon(mut self) -> Result<()> {
        let app_guard = self.plugins_mut().take_app_guard();
        let plugin_result = self.plugins_mut().shutdown().await;
        let kernel_result = self.stop_kernel().await;
        drop(app_guard);
        combine_shutdown(plugin_result, kernel_result)
    }

    async fn stop_kernel(&mut self) -> std::result::Result<(), String> {
        let deadline = Instant::now() + FABRIC_SHUTDOWN_DEADLINE;
        self.kernel
            .as_mut()
            .expect("Fabric kernel owner is available")
            .shutdown_by(deadline)
            .await
    }
}

fn combine_shutdown(
    plugin_result: PluginResult,
    kernel_result: std::result::Result<(), String>,
) -> Result<()> {
    match (plugin_result, kernel_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(Box::new(error)),
        (Ok(()), Err(error)) => Err(error.into()),
        (Err(plugin), Err(kernel)) => Err(format!(
            "plugin shutdown failed: {plugin}; Fabric kernel shutdown failed: {kernel}"
        )
        .into()),
    }
}

impl Drop for RuntimeOwner {
    fn drop(&mut self) {
        let app_guard = self
            .plugins
            .as_mut()
            .and_then(PluginManager::take_app_guard);
        if let Some(mut plugins) = self.plugins.take() {
            plugins.begin_shutdown();
            plugins.disarm_drop_spawn();
            drop(plugins);
        }
        drop(self.kernel.take());
        drop(app_guard);
    }
}
