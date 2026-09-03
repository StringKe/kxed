use super::{App, Running};
use crate::plugin::PluginManager;
use crate::{
    validate_task_concurrency, validate_udp_idle_timeout, wait_for_shutdown_signal, FabricKernel,
    PluginRoutes, Result, RuntimeConfig, RuntimeConfigParts, RuntimeOwner, APP_SLOT,
};

impl App {
    pub async fn run(self) -> Result<()> {
        let running = self.start().await?;
        let signal = wait_for_shutdown_signal().await;
        let shutdown = running.shutdown().await;
        signal?;
        shutdown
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
        crate::assembly::DefaultAssembly::install(
            &mut self,
            owner.plugins_mut(),
            crate::assembly::AssemblySettings {
                capabilities,
                http_max_in_flight: server.http_max_in_flight,
                task,
                resident,
                udp_idle_timeout,
                fabric,
            },
            custom_plugins,
        )?;
        owner.plugins_mut().boot().await?;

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
