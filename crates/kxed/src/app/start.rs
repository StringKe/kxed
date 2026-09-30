use super::{App, Running};
use crate::plugin::PluginManager;
use crate::{
    validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout, AppErr,
    ConfigRepository, FabricKernel, PluginRoutes, Result, RuntimeConfig, RuntimeConfigParts,
    RuntimeOwner, ShutdownSignals, APP_SLOT,
};
use std::future::Future;
use tokio::sync::oneshot;
use tracing::Instrument;

/// 第二个停机信号强制结束进程时的退出码。
const FORCED_EXIT_CODE: i32 = 1;

enum Startup {
    Ready(Box<Running>),
    /// 启动被中止：已启动 plugin 已收尾、kernel 已停机，携带收尾结果。
    Aborted(Result<()>),
}

impl App {
    pub async fn run(self) -> Result<()> {
        // 必须早于启动注册：否则启动期的 SIGTERM 要么直接杀掉进程跳过回滚，要么被吞掉。
        let mut signals = ShutdownSignals::register()?;
        let (abort, aborted) = oneshot::channel();
        let startup = spawn_startup(self, aborted);
        tokio::pin!(startup);
        let running = tokio::select! {
            started = &mut startup => match started? {
                Startup::Ready(running) => *running,
                Startup::Aborted(result) => return result,
            },
            signal = signals.recv() => {
                signal?;
                tracing::info!(target: "kxed::plugin", "shutdown signal received during startup, rolling back");
                drop(abort);
                return match or_force_exit(&mut signals, startup).await? {
                    Startup::Ready(running) => or_force_exit(&mut signals, running.shutdown()).await,
                    Startup::Aborted(result) => result,
                };
            }
        };
        let failed = tokio::select! {
            signal = signals.recv() => {
                let shutdown = or_force_exit(&mut signals, running.shutdown()).await;
                signal?;
                return shutdown;
            }
            failures = running.terminal_failure() => failures,
        };
        let summary = failed
            .iter()
            .map(|(plugin, reasons)| format!("{plugin}: {}", reasons.join("; ")))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::error!(target: "kxed::plugin", failures = %summary, "plugin failed terminally, shutting down");
        if let Err(error) = or_force_exit(&mut signals, running.shutdown()).await {
            tracing::error!(error = %error, "runtime shutdown failed");
        }
        Err(AppErr::message(format!("plugin failed terminally: {summary}")).into())
    }

    pub async fn start(self) -> Result<Running> {
        // 调用方丢弃这个 future 时 sender 随之丢弃，启动任务据此中止并对已启动 plugin 走有界收尾。
        let (_abort, aborted) = oneshot::channel();
        match spawn_startup(self, aborted).await? {
            Startup::Ready(running) => Ok(*running),
            Startup::Aborted(result) => {
                result?;
                Err(AppErr::message("application startup was aborted").into())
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
        let mut owner = RuntimeOwner::new(plugins, kernel);
        owner.provide_kernel_state()?;
        let fabric = owner
            .plugins()
            .app_state()
            .require::<crate::FabricHandle>()?
            .as_ref()
            .clone();
        owner
            .plugins_mut()
            .provide_framework_state(crate::assembly::process_topology(&fabric))?;
        // livecell plugin 在 build 期就按 mesh 判定 forward 与 fail-closed 守卫，
        // 注入必须早于任何 plugin 注册，否则 N>1 会静默走单进程路径。
        #[cfg(feature = "livecell")]
        owner
            .plugins_mut()
            .provide_framework_state(crate::assembly::installed_livecell_mesh(fabric.clone()))?;
        crate::assembly::DefaultAssembly::install(
            &mut self,
            owner.plugins_mut(),
            crate::assembly::AssemblySettings {
                capabilities,
                http_max_in_flight: server.http_max_in_flight,
                http_timeouts: server.http_timeouts,
                task,
                task_storage,
                resident,
                udp_idle_timeout,
                fabric,
            },
            custom_plugins,
        )?;
        let booted = tokio::select! {
            biased;
            _ = &mut aborted => None,
            result = owner.plugins_mut().boot() => Some(result),
        };
        match booted {
            Some(Ok(())) => {}
            Some(Err(error)) => {
                if let Err(cleanup) = owner.abandon().await {
                    tracing::error!(error = %cleanup, "startup rollback cleanup failed");
                }
                return Err(error.into());
            }
            None => return Ok(Startup::Aborted(owner.abandon().await)),
        }
        warn_unclaimed_config_namespaces(&owner);

        let state = owner.plugins().app_state();
        let runtime = state
            .require::<crate::assembly::RuntimeViewState>()?
            .runtime
            .clone();
        let transport = state.require::<crate::assembly::TransportState>()?;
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
}

/// 启动跑在独立 task 里：调用方被取消时它仍能把已启动 plugin 的 drain/shutdown 与 kernel 停机做完。
fn spawn_startup(
    app: App,
    aborted: oneshot::Receiver<()>,
) -> impl Future<Output = Result<Startup>> {
    kxed_core::install_handler_panic_hook();
    let task = tokio::spawn(app.boot(aborted).in_current_span());
    async move {
        match task.await {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(AppErr::message(format!("startup task failed: {error}")).into()),
        }
    }
}

/// 停机卡住时第二个信号是唯一的出口，不能再等 lifecycle 的 deadline。
async fn or_force_exit<T>(signals: &mut ShutdownSignals, stopping: impl Future<Output = T>) -> T {
    tokio::pin!(stopping);
    tokio::select! {
        biased;
        output = &mut stopping => output,
        _ = signals.recv() => {
            tracing::error!(target: "kxed::plugin", "second shutdown signal received, forcing exit");
            std::process::exit(FORCED_EXIT_CODE);
        }
    }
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
