use super::{EventPlugin, MailboxPlugin, PresencePlugin, RuntimeViewPlugin, TransportPlugin};
use crate::plugin::{CleanupBarrier, PluginManager, PluginRegistry, PluginResult};
use crate::{App, TransportLimits, MAX_APP_VERSION_BYTES};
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
    pub(crate) fabric: crate::FabricHandle,
}

impl DefaultAssembly {
    pub(crate) fn validate(app: &App) -> PluginResult {
        if let Some(error) = app.startup_errors.first() {
            return Err(error.clone().into());
        }
        if app
            .version
            .as_ref()
            .is_some_and(|version| version.is_empty() || version.len() > MAX_APP_VERSION_BYTES)
        {
            return Err(format!("App::version must be 1..={MAX_APP_VERSION_BYTES} bytes").into());
        }
        EventPlugin::validate(&app.events)?;
        crate::check_kind_collision().map_err(|error| error.to_string().into())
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
        for provide in std::mem::take(&mut app.provided) {
            provide(plugins)?;
        }
        let readiness = plugins.readiness();
        let lifecycle = plugins.lifecycle();
        plugins.register(PresencePlugin::new())?;
        plugins.register(EventPlugin::new(std::mem::take(&mut app.events)))?;
        plugins.register(kxed_resident::ResidentPlugin::new(resident))?;
        let adapter = std::sync::Arc::new(super::FabricTaskAdapter::new(fabric.clone()));
        let control = std::sync::Arc::new(super::FabricTaskControlAdapter::new(fabric.clone()));
        let cron_placement = std::sync::Arc::new(super::FabricCronPlacement::new(fabric));
        let plugin = kxed_task::TaskPlugin::new(task)
            .with_adapter(adapter)
            .with_cron_placement(cron_placement)
            .with_control_adapter(control);
        // 没有 Task 声明就没有可提交或可排期的 Task，打开存储只会让不用 Task 的应用也要配置并承担它。
        let declared = kxed_task::validate_registry().is_ok_and(|tasks| !tasks.is_empty());
        let plugin = if let Some(store) = app.task_store.take() {
            plugin.with_storage(store)
        } else if declared {
            task_storage.configure(plugin)
        } else {
            plugin
        };
        plugins.register(plugin)?;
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
        // custom plugin 的 start 里 ctx.state::<RuntimeViewState>() 必须已可用，这条边不能靠注册下标
        // 在拓扑排序里打破平局来表达。
        let framework_plugins = plugins.registered_ids()?;
        plugins.register_all_after(custom, framework_plugins)?;

        let mailbox_after = plugins.registered_ids()?;
        plugins.register(MailboxPlugin::new(mailbox_after))?;
        let transport_after = plugins.registered_ids()?;
        let security_registered = security_registered(&transport_after);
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

#[cfg(feature = "security")]
fn security_registered(registered: &[crate::PluginId]) -> bool {
    registered.contains(&crate::PluginId::of::<
        crate::plugins::security::SecurityPlugin,
    >())
}

#[cfg(not(feature = "security"))]
fn security_registered(_registered: &[crate::PluginId]) -> bool {
    false
}
