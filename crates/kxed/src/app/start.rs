use super::builder::CronRegistration;
use super::{App, Running};
use crate::assembly::{AssemblySettings, TransportState};
use crate::plugin::{PluginError, PluginManager, PluginRegistry};
use crate::runtime::RuntimeConfig;
use crate::runtime::{
    validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout, FabricKernel,
    Runtime, RuntimeConfigParts, RuntimeOwner, TransportLimits, APP_SLOT,
};
use crate::Result;
use kxed_core::crypto::WebhookSources;
use kxed_fabric::FabricHandle;
use kxed_task::{TaskService, TaskSettings};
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
    /// 启动全部 plugin 与监听，ready 后返回 [`Running`]；不注册停机信号，停机由调用方 `shutdown`。一次性运维命令写 `#[derive(Command)]`。
    /// # Errors
    /// 配置非法、监听绑定失败、任一 plugin 启动失败或 Cron 排程失败时，先对已启动的 plugin 收尾再返回错误。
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
        let runtime_config = RuntimeConfig::from_repository(self.loader().load()?)?;
        let RuntimeConfigParts {
            fabric: config,
            repository,
            server,
            mut task,
            task_storage,
            resident,
        } = runtime_config.into_parts();
        super::config_report::log_sources(&repository);
        let strict_config = super::config_report::strict(&repository)?;
        let mut registered =
            crate::assembly::DefaultAssembly::registered_ids(self.plugins.config_reader_ids());
        registered.extend(
            self.declared_plugins
                .iter()
                .flat_map(super::builder::DeclaredPlugin::config_reader_ids),
        );
        let section_errors = kxed_core::check_registered_sections(&repository, &registered);
        if !section_errors.is_empty() {
            return Err(super::cli::exit::ConfigErrors(section_errors).into());
        }
        super::config_report::check_unclaimed(&repository, strict_config)?;
        self.build_configured(&repository)?;
        super::config_report::check_unregistered_owners(&repository, &registered, strict_config)?;
        // 取指纹会把读到的 section 记为应用自用，必须排在未注册 owner 的判定之后。
        let consistent = kxed_fabric::cluster_consistent_digest(
            &kxed_fabric::cluster_consistent_fingerprints(&repository),
        );
        let process_local = kxed_fabric::allowed_process_local(&repository)?;
        self.http_addr.get_or_insert(server.http);
        if self.ws_addr.is_none() {
            self.ws_addr = server.websocket;
        }
        self.tcp_binds = Some(server.tcp);
        self.udp_binds = Some(server.udp);
        if self.management_addr.is_none() {
            self.management_addr = server.management;
        }
        let capabilities = config.capabilities;
        let addr_file = server.addr_file;
        let mut transport = server.limits;
        self.apply_overrides(&mut task, &mut transport)?;
        let cron_generation = super::cron::cron_generation(task.cron_generation);
        // App 的登记错误与声明校验是预检判 78 的同一组判定，这里保留同一类别。
        crate::assembly::DefaultAssembly::validate(&self).map_err(PluginError::into_config)?;
        tokio::select! {
            biased;
            _ = &mut aborted => return Ok(Startup::Aborted(Ok(()))),
            built = self.build_deferred(&repository) => built?,
        }
        self.check_declared()?;
        kxed_core::set_slow_poll_threshold(transport.slow_poll_threshold);
        self.install_error_reporting()?;
        self.register_health_checks();
        let custom_plugins = std::mem::take(&mut self.plugins);
        let mut plugins = PluginManager::new();
        plugins.hold_app_guard(app_guard)?;
        plugins.provide_framework_state(repository)?;
        plugins.provide_framework_state(kxed_core::WsRoutes::default())?;
        plugins.provide_framework_state(kxed_core::command::StatSections::default())?;
        plugins.provide_framework_state(kxed_core::ManagementRoutes::default())?;
        plugins.provide_framework_state(kxed_core::HttpDrainSignal::default())?;
        let webhook_sources = self.webhook_sources.iter().copied();
        plugins.provide_framework_state(WebhookSources::new(webhook_sources))?;
        plugins.provide_framework_state(kxed_core::HttpBodyLimit::new(
            transport.http_max_body_bytes,
        ))?;
        let kernel = tokio::select! {
            biased;
            _ = &mut aborted => return Ok(Startup::Aborted(Ok(()))),
            kernel = FabricKernel::boot(config, plugins.readiness()) => kernel?,
        };
        let fabric = kernel.state().fabric;
        fabric.publish_cluster_consistent(consistent);
        let settings = AssemblySettings {
            capabilities,
            transport,
            serve: server.serve,
            task,
            task_storage,
            resident,
            fabric: fabric.clone(),
        };
        let mut owner = RuntimeOwner::new(plugins, kernel);
        let topology = crate::assembly::process_topology(&fabric);
        process_local
            .into_iter()
            .for_each(|surface| topology.allow_process_local(surface));
        if let Err(error) = self.install(&mut owner, &fabric, topology, settings, custom_plugins) {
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
        // metrics recorder 在 plugin 启动期才安装，丢弃计数要等它就位再登记。
        kxed_core::report::register_metrics();
        let (runtime, transport) = match running_parts(&owner) {
            Ok(parts) => parts,
            Err(error) => return Err(abandon_with(owner, error).await),
        };
        #[cfg(feature = "otel")]
        crate::telemetry::publish_metrics(&runtime);
        let crons = std::mem::take(&mut self.crons);
        let service = owner.plugins().app_state().get::<TaskService>();
        let scheduled = tokio::select! {
            biased;
            _ = &mut aborted => None,
            result = schedule_crons(service, crons, &self.cron_names, cron_generation) => Some(result),
        };
        match scheduled {
            Some(Ok(())) => {}
            Some(Err(error)) => return Err(abandon_with(owner, error).await),
            None => return Ok(Startup::Aborted(owner.abandon().await)),
        }
        if let Some(path) = addr_file {
            if let Err(error) = super::addr_file::write(&path, &transport, &fabric) {
                return Err(abandon_with(owner, error).await);
            }
        }
        Ok(Startup::Ready(Box::new(Running {
            app: crate::AppCtx::new(runtime.plugin_state.clone()),
            runtime,
            owner: Some(owner),
            http: transport.http,
            ws: transport.ws,
            tcp: transport.tcp.clone(),
            udp: transport.udp.clone(),
            management: transport.management,
        })))
    }

    /// setter 覆盖值按对应 section 的同一范围校验，`start` 与预检共用。
    pub(super) fn apply_overrides(
        &self,
        task: &mut TaskSettings,
        transport: &mut TransportLimits,
    ) -> Result<()> {
        if let Some(concurrency) = self.task_concurrency {
            task.concurrency = validate_task_concurrency(concurrency)?;
            validate_task_settings(task)?;
        }
        let udp_idle_timeout = self.udp_idle_timeout.unwrap_or(transport.udp_idle_timeout);
        transport.udp_idle_timeout = validate_udp_idle_timeout(udp_idle_timeout)?;
        Ok(())
    }

    /// 只声明不注册时，预检按声明认领的 section 在 start 期没有 plugin 读取，两边结论会分叉；`plugins_with` 的实例此时已注册。
    fn check_declared(&self) -> Result<()> {
        let registered = self.plugins.ids();
        let missing: Vec<&str> = self
            .declared_plugins
            .iter()
            .filter(|declared| !registered.contains(&declared.id))
            .map(|declared| declared.id.name())
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(PluginError::config(format!(
            "App::declare_plugin declared {} but the App does not register it with App::plugin",
            missing.join(", ")
        ))
        .into())
    }

    fn install(
        &mut self,
        owner: &mut RuntimeOwner,
        #[cfg_attr(not(feature = "livecell"), allow(unused_variables))] fabric: &FabricHandle,
        topology: kxed_core::ProcessTopology,
        settings: AssemblySettings,
        custom_plugins: PluginRegistry,
    ) -> Result<()> {
        owner.provide_kernel_state()?;
        owner.plugins_mut().provide_framework_state(topology)?;
        // livecell plugin 在 build 期就按 mesh 判定 forward 与 fail-closed 守卫，
        // 注入必须早于任何 plugin 注册，否则 N>1 会静默走单进程路径。
        #[cfg(feature = "livecell")]
        owner
            .plugins_mut()
            .provide_framework_state(crate::assembly::installed_livecell_mesh(fabric.clone()))?;
        // notify plugin 在 start 里读在线推送的注入位，注入必须早于任何 plugin 注册。
        #[cfg(feature = "notify")]
        owner
            .plugins_mut()
            .provide_framework_state(crate::assembly::installed_user_push())?;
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
    "application startup was aborted".into()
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
            Err(error) => Err(format!("startup task failed: {error}").into()),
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

/// 排程要求 TaskService 已激活，所以只能在全部 plugin ready 之后进行。没有 `App::cron` 也要对账：删掉最后一个声明的计划同样要取消。
async fn schedule_crons(
    service: Option<Arc<TaskService>>,
    crons: Vec<CronRegistration>,
    declared: &[(&'static str, &'static str)],
    generation: u64,
) -> Result<()> {
    let Some(service) = service else {
        if crons.is_empty() {
            return Ok(());
        }
        return Err("App::cron requires the TaskService".into());
    };
    if !crons.is_empty() {
        tracing::info!(
            generation,
            "declaring App::cron schedules; a process of a lower generation neither rewrites nor cancels them"
        );
    }
    for schedule in crons {
        schedule(service.clone(), generation).await?;
    }
    // 对账只清理不再声明的计划，存储暂时不可用时不拖垮启动，失败后转入后台重试。
    service
        .reconcile_app_crons(declared.to_vec(), generation)
        .await;
    Ok(())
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
