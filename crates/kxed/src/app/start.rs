use super::{App, Running};
use crate::assembly::{AssemblySettings, TransportState};
use crate::plugin::{PluginManager, PluginRegistry};
use crate::{
    validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout, AppErr,
    ConfigRepository, FabricHandle, FabricKernel, PluginRoutes, Result, Runtime, RuntimeConfig,
    RuntimeConfigParts, RuntimeOwner, APP_SLOT,
};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::oneshot;
use tracing::Instrument;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

pub(super) enum Startup {
    Ready(Box<Running>),
    /// 启动被中止：已启动 plugin 已收尾、kernel 已停机，携带收尾结果。
    Aborted(Result<()>),
}

impl App {
    pub async fn start(self) -> Result<Running> {
        // 调用方丢弃这个 future 时 sender 随之丢弃，启动任务据此中止并对已启动 plugin 走有界收尾。
        let (_abort, aborted) = oneshot::channel();
        match spawn_startup(self, aborted).await? {
            Startup::Ready(running) => Ok(*running),
            Startup::Aborted(result) => {
                result?;
                Err(aborted_startup())
            }
        }
    }

    async fn boot(mut self, mut aborted: oneshot::Receiver<()>) -> Result<Startup> {
        let app_guard = tokio::select! {
            biased;
            _ = &mut aborted => return Ok(Startup::Aborted(Ok(()))),
            guard = APP_SLOT.clone().lock_owned() => guard,
        };
        let runtime_config = match self.runtime_config.take() {
            Some(config) => config,
            None => RuntimeConfig::load()?,
        };
        let RuntimeConfigParts {
            fabric: config,
            repository,
            server,
            mut task,
            task_storage,
            resident,
        } = runtime_config.into_parts();
        self.http_addr.get_or_insert(server.http);
        if self.ws_addr.is_none() {
            self.ws_addr = server.websocket;
        }
        self.tcp_addr.get_or_insert(server.tcp);
        self.udp_addr.get_or_insert(server.udp);
        if self.management_addr.is_none() {
            self.management_addr = server.management;
        }
        let capabilities = config.capabilities;
        if let Some(concurrency) = self.task_concurrency {
            task.running_concurrency = validate_task_concurrency(concurrency)?;
            validate_task_settings(&task)?;
        }
        let udp_idle_timeout =
            validate_udp_idle_timeout(self.udp_idle_timeout.unwrap_or(server.udp_idle_timeout))?;
        let custom_plugins = std::mem::take(&mut self.plugins);
        crate::assembly::DefaultAssembly::validate(&self)?;
        let mut plugins = PluginManager::new();
        plugins.hold_app_guard(app_guard)?;
        plugins.provide_framework_state(repository)?;
        plugins.provide_framework_state(PluginRoutes::default())?;
        let kernel = tokio::select! {
            biased;
            _ = &mut aborted => return Ok(Startup::Aborted(Ok(()))),
            kernel = FabricKernel::boot(config, plugins.readiness()) => kernel?,
        };
        let fabric = kernel.state().fabric;
        let settings = AssemblySettings {
            capabilities,
            http_max_in_flight: server.http_max_in_flight,
            http_timeouts: server.http_timeouts,
            task,
            task_storage,
            resident,
            udp_idle_timeout,
            fabric: fabric.clone(),
        };
        let mut owner = RuntimeOwner::new(plugins, kernel);
        if let Err(error) = self.install(&mut owner, &fabric, settings, custom_plugins) {
            return Err(abandon_with(owner, error).await);
        }
        let readiness = owner.plugins().readiness();
        let booted = {
            let boot = owner.plugins_mut().boot();
            tokio::pin!(boot);
            tokio::select! {
                biased;
                // 回滚一旦开始就不能丢弃：中途放弃会打断 completion barrier，abandon 又会重跑 drain/shutdown。
                _ = &mut aborted => if readiness.is_draining() { Some(boot.await) } else { None },
                result = &mut boot => Some(result),
            }
        };
        match booted {
            Some(Ok(())) => {}
            Some(Err(error)) => return Err(abandon_with(owner, error.into()).await),
            None => return Ok(Startup::Aborted(owner.abandon().await)),
        }
        warn_unclaimed_config_namespaces(&owner);
        let (runtime, transport) = match running_parts(&owner) {
            Ok(parts) => parts,
            Err(error) => return Err(abandon_with(owner, error).await),
        };
        Ok(Startup::Ready(Box::new(Running {
            runtime,
            owner: Some(owner),
            http: transport.http,
            ws: transport.ws,
            tcp: transport.tcp,
            udp: transport.udp,
            management: transport.management,
        })))
    }

    fn install(
        &mut self,
        owner: &mut RuntimeOwner,
        fabric: &FabricHandle,
        settings: AssemblySettings,
        custom_plugins: PluginRegistry,
    ) -> Result<()> {
        owner.provide_kernel_state()?;
        owner
            .plugins_mut()
            .provide_framework_state(crate::assembly::process_topology(fabric))?;
        // livecell plugin 在 build 期就按 mesh 判定 forward 与 fail-closed 守卫，
        // 注入必须早于任何 plugin 注册，否则 N>1 会静默走单进程路径。
        #[cfg(feature = "livecell")]
        owner
            .plugins_mut()
            .provide_framework_state(crate::assembly::installed_livecell_mesh(fabric.clone()))?;
        crate::assembly::DefaultAssembly::install(
            self,
            owner.plugins_mut(),
            settings,
            custom_plugins,
        )?;
        Ok(())
    }
}

pub(super) fn aborted_startup() -> BoxError {
    AppErr::message("application startup was aborted").into()
}

/// 启动跑在独立 task 里：调用方被取消时它仍能把已启动 plugin 的 drain/shutdown 与 kernel 停机做完。
pub(super) fn spawn_startup(
    app: App,
    aborted: oneshot::Receiver<()>,
) -> impl Future<Output = Result<Startup>> {
    kxed_core::install_handler_panic_hook();
    let task = tokio::spawn(
        async move {
            let startup = app.boot(aborted).await;
            // 调用方可能已丢弃等待，收尾失败只能在这里留下记录。
            if let Ok(Startup::Aborted(Err(error))) = &startup {
                tracing::error!(error = %error, "aborted startup cleanup failed");
            }
            startup
        }
        .in_current_span(),
    );
    async move {
        match task.await {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(AppErr::message(format!("startup task failed: {error}")).into()),
        }
    }
}

/// RuntimeOwner 的 Drop 只做 emergency stop 不发 Departing，owner 建立之后的启动错误都要经 abandon 收尾。
async fn abandon_with(owner: RuntimeOwner, error: BoxError) -> BoxError {
    if let Err(cleanup) = owner.abandon().await {
        tracing::error!(error = %cleanup, "startup rollback cleanup failed");
    }
    error
}

fn running_parts(owner: &RuntimeOwner) -> Result<(Arc<Runtime>, Arc<TransportState>)> {
    let state = owner.plugins().app_state();
    let runtime = state
        .require::<crate::assembly::RuntimeViewState>()?
        .runtime
        .clone();
    let transport = state.require::<TransportState>()?;
    Ok((runtime, transport))
}

/// namespace 归属只在 `ConfigSection` 被读取时登记，所以这条诊断必须等全部 plugin boot 完。
/// 拼错第一段的配置（`KXED__SERVR__HTTP__BIND`）不属于任何 schema，进程会静默用默认值跑起来。
fn warn_unclaimed_config_namespaces(owner: &RuntimeOwner) {
    let Some(repository) = owner.plugins().app_state().get::<ConfigRepository>() else {
        return;
    };
    for namespace in repository.unclaimed_namespaces() {
        tracing::warn!(
            target: "kxed::config",
            namespace = %namespace,
            "config namespace has no schema owner and is ignored"
        );
    }
}
