use super::{EventPlugin, MailboxPlugin, PresencePlugin, RuntimeViewPlugin, TransportPlugin};
use crate::App;
use crate::jobs::check_kind_collision;
use crate::plugin::{CleanupBarrier, PluginId, PluginManager, PluginRegistry, PluginResult};
use crate::server::{MAX_APP_VERSION_BYTES, TransportLimits};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DefaultAssembly;

pub(crate) struct AssemblySettings {
    pub(crate) capabilities: kxed_core::ProcessCapabilities,
    pub(crate) transport: TransportLimits,
    pub(crate) serve: crate::server::HttpServeConfig,
    pub(crate) task: kxed_runtime::task::TaskSettings,
    pub(crate) task_storage: crate::server::TaskStorageBackend,
    pub(crate) resident: kxed_runtime::resident::ResidentSettings,
    pub(crate) fabric: kxed_runtime::fabric::FabricHandle,
}

impl DefaultAssembly {
    /// `install` 注册的 framework plugin 加上 `custom`；start 与预检用同一份构造，两边看到同一组 plugin。
    pub(crate) fn registered_ids(custom: impl IntoIterator<Item = PluginId>) -> Vec<PluginId> {
        let mut ids = vec![
            PluginId::of::<PresencePlugin>(),
            PluginId::of::<EventPlugin>(),
            PluginId::of::<kxed_runtime::resident::ResidentPlugin>(),
            PluginId::of::<kxed_runtime::task::TaskPlugin>(),
            PluginId::of::<kxed_runtime::procedure::ProcedurePlugin>(),
            PluginId::of::<RuntimeViewPlugin>(),
            PluginId::of::<MailboxPlugin>(),
            PluginId::of::<TransportPlugin>(),
        ];
        ids.extend(custom);
        ids
    }

    /// 没有 Task 声明与 durable 订阅者时只有 `.within` 与维护状态用得到存储：缺省 SQLite 文件和沿用的业务库都不作 Task 存储打开，显式 `tasks.storage.url` 指向别的 SQL 库或 Redis、Valkey 时打开。
    /// `about` 用同一判定显示存储，与命令实际看到的一致。
    pub(crate) fn opens_task_storage(task_storage: &crate::server::TaskStorageBackend) -> bool {
        let declared = kxed_runtime::task::validate_registry()
            .is_ok_and(kxed_runtime::event::durable::needs_task_storage);
        let joinable = match task_storage {
            crate::server::TaskStorageBackend::Memory => false,
            #[cfg(feature = "task-sql")]
            crate::server::TaskStorageBackend::Sql(config) => !config.is_default_or_memory(),
            #[cfg(feature = "task-sql")]
            crate::server::TaskStorageBackend::Business(_) => false,
            #[cfg(feature = "task-redis")]
            crate::server::TaskStorageBackend::Redis(_) => true,
        };
        declared || joinable
    }

    /// `install` 与预检用同一份构造，Task 存储的进程内判定才一致。
    /// 没有打开 Task 存储时，沿用的业务库只承载维护状态的共享控制表，有 Task 声明与否都用 `database.url` 这一份配置；没有业务库时维护状态写本机文件。
    pub(crate) fn task_plugin(
        task: kxed_runtime::task::TaskSettings,
        task_storage: crate::server::TaskStorageBackend,
        store: Option<Arc<dyn kxed_runtime::task::storage::TaskStore>>,
    ) -> kxed_runtime::task::TaskPlugin {
        let plugin = kxed_runtime::task::TaskPlugin::new(task);
        if let Some(store) = store {
            plugin.with_storage(store)
        } else if matches!(task_storage, crate::server::TaskStorageBackend::Memory) {
            plugin.with_local_maintenance()
        } else if Self::opens_task_storage(&task_storage) {
            task_storage.configure(plugin)
        } else {
            Self::unopened_storage(task_storage, plugin)
        }
    }

    #[cfg(feature = "task-sql")]
    fn unopened_storage(
        task_storage: crate::server::TaskStorageBackend,
        plugin: kxed_runtime::task::TaskPlugin,
    ) -> kxed_runtime::task::TaskPlugin {
        if task_storage.is_memory() {
            plugin
        } else if let crate::server::TaskStorageBackend::Business(config) = task_storage {
            plugin.with_maintenance_storage(config)
        } else {
            plugin.with_local_maintenance()
        }
    }

    #[cfg(not(feature = "task-sql"))]
    fn unopened_storage(
        _: crate::server::TaskStorageBackend,
        plugin: kxed_runtime::task::TaskPlugin,
    ) -> kxed_runtime::task::TaskPlugin {
        plugin.with_local_maintenance()
    }

    /// 应用 plugin 可以依赖或误重复注册的 capability plugin，`install` 与预检的依赖图用同一份构造；
    /// RuntimeView、Mailbox 与 Transport 是 crate 私有类型，应用无法依赖或重复注册它们，不进预检的图。
    pub(crate) fn capability_plugins(
        task: kxed_runtime::task::TaskPlugin,
        resident: kxed_runtime::resident::ResidentSettings,
    ) -> PluginRegistry {
        let mut registry = PluginRegistry::new();
        registry
            .register(PresencePlugin::new())
            .register(EventPlugin::new())
            .register(kxed_runtime::resident::ResidentPlugin::new(resident))
            .register(task);
        registry
    }

    /// 预检与启动共用的静态框架能力插件集合：在 [`Self::capability_plugins`] 基础上纳入内置 `ProcedurePlugin`，
    /// 让预检与 `start` 看到同一组静态插件、能力与发布值。
    pub(crate) fn preflight_framework_plugins(
        task: kxed_runtime::task::TaskPlugin,
        resident: kxed_runtime::resident::ResidentSettings,
        procedure: kxed_runtime::procedure::ProcedurePlugin,
    ) -> PluginRegistry {
        let mut registry = Self::capability_plugins(task, resident);
        registry.register(procedure);
        registry
    }

    /// 预检 `#[on(E, durable)]` 持久事件订阅是否具备持久 Task 存储：
    /// 内存 Task 存储与内存 SQLite 无法在重启后保留 durable 投递，在 `config check` 与 `App::start` 阶段前置拦截。
    pub(crate) fn check_durable_event_configured(
        task_storage: &crate::server::TaskStorageBackend,
        has_custom_task_store: bool,
    ) -> PluginResult {
        #[cfg(test)]
        let subscribers: Vec<String> = Vec::new();
        #[cfg(not(test))]
        let subscribers = kxed_runtime::event::durable::declared_durable_subscribers();
        Self::check_durable_event_configured_for(task_storage, has_custom_task_store, &subscribers)
    }

    pub(crate) fn check_durable_event_configured_for(
        task_storage: &crate::server::TaskStorageBackend,
        has_custom_task_store: bool,
        subscribers: &[String],
    ) -> PluginResult {
        if subscribers.is_empty() || has_custom_task_store || !task_storage.is_ephemeral() {
            return Ok(());
        }
        Err(crate::plugin::PluginError::config(format!(
            "#[on(E, durable)] subscribers ({}) require persistent Task storage, but Task storage is configured in memory (or in-memory SQLite); enable feature task-sqlite, task-postgres, task-mysql or task-redis and set a persistent tasks.storage.url (or database.url, not sqlite::memory:), or inject a store with App::task_store",
            subscribers.join(", ")
        )))
    }

    pub(crate) fn validate(app: &App) -> PluginResult {
        if let Some(error) = app.startup_errors.first() {
            return Err(error.clone().into());
        }
        Self::validate_declarations(app)
    }

    /// 预检自己列出全部 `startup_errors`，只调这一半，登记错误不会挡住其余判定。
    pub(crate) fn validate_declarations(app: &App) -> PluginResult {
        if app
            .version
            .as_ref()
            .is_some_and(|version| version.is_empty() || version.len() > MAX_APP_VERSION_BYTES)
        {
            return Err(format!("App::version must be 1..={MAX_APP_VERSION_BYTES} bytes").into());
        }
        if app
            .revision
            .as_ref()
            .is_some_and(|revision| revision.is_empty() || revision.len() > MAX_APP_VERSION_BYTES)
        {
            return Err(format!("App::revision must be 1..={MAX_APP_VERSION_BYTES} bytes").into());
        }
        EventPlugin::validate()?;
        kxed_runtime::procedure::validate_registry()?;
        kxed_runtime::procedure::check_app_route_conflicts(app.router.route_table())?;
        check_kind_collision().map_err(|error| error.to_string().into())
    }

    pub(crate) fn install(
        app: &mut App,
        plugins: &mut PluginManager,
        settings: AssemblySettings,
        custom: PluginRegistry,
    ) -> PluginResult {
        let AssemblySettings {
            capabilities,
            transport,
            serve,
            task,
            task_storage,
            resident,
            fabric,
        } = settings;
        crate::topic::bus::install(plugins)?;
        for provide in std::mem::take(&mut app.provided) {
            provide(plugins)?;
        }
        plugins.provide(app.route_names()).map(drop)?;
        #[cfg(feature = "openapi")]
        let documented = !app.router.api_docs.is_empty();
        #[cfg(feature = "openapi")]
        plugins
            .provide(std::mem::take(&mut app.router.api_docs))
            .map(drop)?;
        let readiness = plugins.readiness();
        let lifecycle = plugins.lifecycle();
        let adapter = std::sync::Arc::new(super::FabricTaskAdapter::new(fabric.clone()));
        let control = std::sync::Arc::new(super::FabricTaskControlAdapter::new(fabric.clone()));
        #[cfg(feature = "ledger")]
        plugins
            .provide(super::installed_ledger_placement(fabric.clone()))
            .map(drop)?;
        let cron_placement =
            std::sync::Arc::new(kxed_runtime::task::FabricCronPlacement::new(fabric));
        if app.task_store.is_none()
            && matches!(task_storage, crate::server::TaskStorageBackend::Memory)
            && Self::opens_task_storage(&task_storage)
        {
            tracing::warn!(
                "tasks: this binary declares #[task] handlers but no Task storage is configured, so Tasks run in memory and are lost on restart; enable the task-sqlite, task-postgres, task-mysql or task-redis feature and set tasks.storage.url, or inject a store with App::task_store"
            );
        }
        #[cfg(feature = "task-sql")]
        if app.task_store.is_none()
            && matches!(task_storage, crate::server::TaskStorageBackend::Business(_))
            && !Self::opens_task_storage(&task_storage)
        {
            tracing::info!(
                "tasks: database.url holds only the shared maintenance table kxed_task_control and is not opened as Task storage because this binary has no #[task] and no #[on(E, durable)] subscriber; emit(..).within(..) returns event_transaction_unsupported until one exists or tasks.storage.url is set to that database"
            );
        }
        let task = Self::task_plugin(task, task_storage, app.task_store.take())
            .with_drain_timeout(transport.shutdown.task_drain)
            .with_adapter(adapter)
            .with_cron_placement(cron_placement)
            .with_control_adapter(control);
        let task = std::mem::take(&mut app.task_middleware)
            .into_iter()
            .fold(task, kxed_runtime::task::TaskPlugin::with_middleware);
        plugins.register_all(Self::capability_plugins(task, resident))?;
        let app_version = app
            .version
            .as_deref()
            .unwrap_or(crate::server::metrics::build_info::UNKNOWN_VERSION);
        let app_revision =
            crate::server::metrics::build_info::resolve_app_revision(app.revision.as_deref());
        plugins.register(RuntimeViewPlugin::new(
            app.metrics.clone(),
            readiness,
            lifecycle,
            transport,
            Arc::from(app_version),
            Arc::from(app_revision),
        ))?;
        #[cfg(feature = "livecell-fly")]
        plugins.register(super::FlyQueueAdminPlugin)?;
        #[cfg(all(feature = "livecell-fly", feature = "notify"))]
        plugins.register(super::FlyNotificationsPlugin)?;
        #[cfg(all(feature = "livecell-fly", feature = "notify"))]
        plugins.register(super::FlyNotifyAdminPlugin)?;
        #[cfg(all(feature = "livecell-fly", feature = "inspect"))]
        plugins.register(super::FlyInspectPlugin)?;
        // custom plugin 的 start 里 ctx.require_state::<RuntimeViewState>() 必须已可用，这条边不能靠注册下标在拓扑排序里打破平局来表达。
        let framework_plugins = plugins.registered_ids()?;
        let custom_ids = custom.ids();
        let custom_builtins = App::registry_serves_plugin_procedures(&custom);
        let plugin_builtins = custom_builtins
            || app.serves_plugin_procedures()
            || App::has_plugin_procedures_in(&framework_plugins)
            || App::has_plugin_procedures_in(&custom_ids);
        // `ProcedurePlugin` 仅依赖框架前置插件及可能发布 `ProcedureLayers`/`RecentAuthVerifier`/`SharedReliablePush` 的插件，
        // 且注册在 custom 之前，允许 `OpenApiPlugin`/`WebSsrPlugin` 等插件在 Procedure 之后安全读取 `RpcEndpoint`/`RpcState`。
        let procedure_after = procedure_after_plugins(&framework_plugins);
        plugins.register(
            app.procedure_plugin_with(plugin_builtins)
                .with_after_plugins(procedure_after),
        )?;
        plugins.register_all_after(custom, framework_plugins)?;

        let mailbox_after = plugins.registered_ids()?;
        #[cfg(feature = "openapi")]
        if documented
            && !mailbox_after.contains(&PluginId::of::<crate::plugins::openapi::OpenApiPlugin>())
        {
            tracing::warn!(
                "routes are registered with Router::api but OpenApiPlugin is not registered, so no OpenAPI document is served; add .plugin(OpenApiPlugin::new()) or register the routes with Router::route"
            );
        }
        plugins.register(MailboxPlugin::new(mailbox_after))?;
        let transport_after = plugins.registered_ids()?;
        let security_registered = super::transport::security_registered(&transport_after);
        let transport = TransportPlugin::from_app(
            app,
            capabilities,
            transport_after,
            security_registered,
            serve,
        );
        plugins.register_with_cleanup(transport, CleanupBarrier::Drain)?;
        Ok(())
    }
}

/// 收集 `ProcedurePlugin` 运行期读取或依赖路由外层顺序的前置插件（不拉入无关 custom 插件，避免阻断 `OpenApi`/`WebSsr` 排在其后）。
fn procedure_after_plugins(framework_plugins: &[PluginId]) -> Vec<PluginId> {
    #[allow(unused_mut)]
    let mut after = framework_plugins.to_vec();
    #[cfg(feature = "security")]
    after.push(PluginId::of::<crate::plugins::security::SecurityPlugin>());
    #[cfg(feature = "auth")]
    after.push(PluginId::of::<crate::plugins::auth::AuthPlugin>());
    #[cfg(feature = "reliable-push")]
    after.push(PluginId::of::<
        crate::plugins::reliable_push::ReliablePushPlugin,
    >());
    #[cfg(feature = "livecell-fly")]
    {
        after.push(PluginId::of::<crate::plugins::livecell::FlyAccountPlugin>());
        after.push(PluginId::of::<
            crate::plugins::livecell::FlyStatelessSpokePlugin,
        >());
    }
    // `LivecellPlugin::with_hosts` 在 `ApplicationHooks` 中把主路由包进 `HostLivecellService`；
    // `ProcedurePlugin` 必须排在它之后（更大 rank，倒序应用时先合并到主路由），避免 `#[query(get = "/{code}")]` 盖在后台主机分发外层截走后台页面。
    #[cfg(feature = "livecell")]
    after.push(PluginId::of::<crate::plugins::livecell::LivecellPlugin>());
    after
}
