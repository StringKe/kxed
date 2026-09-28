use super::{App, Running};
use crate::plugin::PluginManager;
use crate::{
    validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout,
    wait_for_shutdown_signal, ConfigRepository, FabricKernel, PluginRoutes, Result, RuntimeConfig,
    RuntimeConfigParts, RuntimeOwner, APP_SLOT,
};

impl App {
    pub async fn run(self) -> Result<()> {
        let running = self.start().await?;
        let failed = tokio::select! {
            signal = wait_for_shutdown_signal() => {
                let shutdown = running.shutdown().await;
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
        if let Err(error) = running.shutdown().await {
            tracing::error!(error = %error, "runtime shutdown failed");
        }
        Err(crate::AppErr::message(format!("plugin failed terminally: {summary}")).into())
    }

    pub async fn start(mut self) -> Result<Running> {
        let app_guard = APP_SLOT.clone().lock_owned().await;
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
        let kernel = FabricKernel::boot(config, plugins.readiness()).await?;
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
        owner.plugins_mut().boot().await?;
        warn_unclaimed_config_namespaces(&owner);

        let state = owner.plugins().app_state();
        let runtime = state
            .require::<crate::assembly::RuntimeViewState>()?
            .runtime
            .clone();
        let transport = state.require::<crate::assembly::TransportState>()?;
        Ok(Running {
            runtime,
            owner: Some(owner),
            http: transport.http,
            ws: transport.ws,
            tcp: transport.tcp,
            udp: transport.udp,
            management: transport.management,
        })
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
