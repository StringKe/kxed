use super::{EventPlugin, MailboxPlugin, PresencePlugin, RuntimeViewPlugin, TransportPlugin};
use crate::jobs::check_kind_collision;
use crate::plugin::{CleanupBarrier, PluginId, PluginManager, PluginRegistry, PluginResult};
use crate::runtime::{TransportLimits, MAX_APP_VERSION_BYTES};
use crate::App;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DefaultAssembly;

pub(crate) struct AssemblySettings {
    pub(crate) capabilities: kxed_core::ProcessCapabilities,
    pub(crate) transport: TransportLimits,
    pub(crate) serve: crate::runtime::HttpServeConfig,
    pub(crate) task: kxed_task::TaskSettings,
    pub(crate) task_storage: crate::runtime::TaskStorageBackend,
    pub(crate) resident: kxed_resident::ResidentSettings,
    pub(crate) fabric: kxed_fabric::FabricHandle,
}

impl DefaultAssembly {
    /// `install` 注册的 framework plugin 加上 `custom`；start 与预检用同一份构造，两边看到同一组 plugin。
    pub(crate) fn registered_ids(custom: impl IntoIterator<Item = PluginId>) -> Vec<PluginId> {
        let mut ids = vec![
            PluginId::of::<PresencePlugin>(),
            PluginId::of::<EventPlugin>(),
            PluginId::of::<kxed_resident::ResidentPlugin>(),
            PluginId::of::<kxed_task::TaskPlugin>(),
            PluginId::of::<RuntimeViewPlugin>(),
            PluginId::of::<MailboxPlugin>(),
            PluginId::of::<TransportPlugin>(),
        ];
        ids.extend(custom);
        ids
    }

    /// 没有 Task 声明与 durable 订阅者时只有 `.within` 与维护状态用得到存储：缺省 SQLite 文件和沿用的业务库都不作 Task 存储打开，
    /// 显式 `tasks.storage.url` 指向别的 SQL 库或 Redis、Valkey 时打开。`about` 用同一判定显示存储，与命令实际看到的一致。
    pub(crate) fn opens_task_storage(task_storage: &crate::runtime::TaskStorageBackend) -> bool {
        let declared =
            kxed_task::validate_registry().is_ok_and(super::durable_event::needs_task_storage);
        let joinable = match task_storage {
            crate::runtime::TaskStorageBackend::Sql(config) => !config.is_default_or_memory(),
            crate::runtime::TaskStorageBackend::Business(_) => false,
            #[cfg(feature = "task-redis")]
            crate::runtime::TaskStorageBackend::Redis(_) => true,
        };
        declared || joinable
    }

    /// `install` 与预检用同一份构造，Task 存储的进程内判定才一致。没有打开 Task 存储时，沿用的业务库只承载维护状态的共享控制表，
    /// 有 Task 声明与否都用 `database.url` 这一份配置；没有业务库时维护状态写本机文件。
    pub(crate) fn task_plugin(
        task: kxed_task::TaskSettings,
        task_storage: crate::runtime::TaskStorageBackend,
        store: Option<Arc<dyn kxed_task::storage::TaskStore>>,
    ) -> kxed_task::TaskPlugin {
        let plugin = kxed_task::TaskPlugin::new(task);
        if let Some(store) = store {
            plugin.with_storage(store)
        } else if Self::opens_task_storage(&task_storage) {
            task_storage.configure(plugin)
        } else if task_storage.is_memory() {
            plugin
        } else if let crate::runtime::TaskStorageBackend::Business(config) = task_storage {
            plugin.with_maintenance_storage(config)
        } else {
            plugin.with_local_maintenance()
        }
    }

    /// 应用 plugin 可以依赖或误重复注册的 capability plugin，`install` 与预检的依赖图用同一份构造；
    /// RuntimeView、Mailbox 与 Transport 是 crate 私有类型，应用无法依赖或重复注册它们，不进预检的图。
    pub(crate) fn capability_plugins(
        task: kxed_task::TaskPlugin,
        resident: kxed_resident::ResidentSettings,
    ) -> PluginRegistry {
        let mut registry = PluginRegistry::new();
        registry
            .register(PresencePlugin::new())
            .register(EventPlugin::new())
            .register(kxed_resident::ResidentPlugin::new(resident))
            .register(task);
        registry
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
        EventPlugin::validate()?;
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
        app.provide_policies();
        for provide in std::mem::take(&mut app.provided) {
            provide(plugins)?;
        }
        plugins.provide(app.router.route_names()).map(drop)?;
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
        let cron_placement = std::sync::Arc::new(super::FabricCronPlacement::new(fabric));
        if app.task_store.is_none()
            && matches!(
                task_storage,
                crate::runtime::TaskStorageBackend::Business(_)
            )
            && !Self::opens_task_storage(&task_storage)
        {
            tracing::info!("tasks: database.url holds only the shared maintenance table kxed_task_control and is not opened as Task storage because this binary has no #[task] and no #[on(E, durable)] subscriber; emit(..).within(..) returns event_transaction_unsupported until one exists or tasks.storage.url is set to that database");
        }
        let task = Self::task_plugin(task, task_storage, app.task_store.take())
            .with_adapter(adapter)
            .with_cron_placement(cron_placement)
            .with_control_adapter(control);
        let task = std::mem::take(&mut app.task_middleware)
            .into_iter()
            .fold(task, kxed_task::TaskPlugin::with_middleware);
        plugins.register_all(Self::capability_plugins(task, resident))?;
        let app_version = app
            .version
            .as_deref()
            .unwrap_or(crate::runtime::metrics::build_info::UNKNOWN_VERSION);
        plugins.register(RuntimeViewPlugin::new(
            app.metrics.clone(),
            readiness,
            lifecycle,
            transport,
            Arc::from(app_version),
        ))?;
        #[cfg(feature = "livecell-fly")]
        plugins.register(super::FlyQueueAdminPlugin)?;
        #[cfg(all(feature = "livecell-fly", feature = "notify"))]
        plugins.register(super::FlyNotificationsPlugin)?;
        #[cfg(all(feature = "livecell-fly", feature = "inspect"))]
        plugins.register(super::FlyInspectPlugin)?;
        // custom plugin 的 start 里 ctx.require_state::<RuntimeViewState>() 必须已可用，这条边不能靠注册下标
        // 在拓扑排序里打破平局来表达。
        let framework_plugins = plugins.registered_ids()?;
        plugins.register_all_after(custom, framework_plugins)?;

        let mailbox_after = plugins.registered_ids()?;
        #[cfg(feature = "openapi")]
        if documented
            && !mailbox_after.contains(&PluginId::of::<crate::plugins::openapi::OpenApiPlugin>())
        {
            tracing::warn!("routes are registered with Router::api but OpenApiPlugin is not registered, so no OpenAPI document is served; add .plugin(OpenApiPlugin::new()) or register the routes with Router::route");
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
