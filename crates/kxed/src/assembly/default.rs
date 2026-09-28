use super::{EventPlugin, MailboxPlugin, PresencePlugin, RuntimeViewPlugin, TransportPlugin};
use crate::plugin::{CleanupBarrier, PluginManager, PluginRegistry, PluginResult};
use crate::App;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DefaultAssembly;

pub(crate) struct AssemblySettings {
    pub(crate) capabilities: kxed_core::ProcessCapabilities,
    pub(crate) http_max_in_flight: usize,
    pub(crate) http_timeouts: crate::HttpTimeouts,
    pub(crate) task: kxed_task::TaskSettings,
    pub(crate) task_storage: crate::runtime::TaskStorageBackend,
    pub(crate) resident: kxed_resident::ResidentSettings,
    pub(crate) udp_idle_timeout: std::time::Duration,
    pub(crate) fabric: crate::FabricHandle,
}

impl DefaultAssembly {
    pub(crate) fn validate(app: &App) -> PluginResult {
        EventPlugin::validate(&app.events)?;
        kxed_task::validate_registry().map_err(|error| error.to_string())?;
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
            http_max_in_flight,
            http_timeouts,
            task,
            task_storage,
            resident,
            udp_idle_timeout,
            fabric,
        } = settings;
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
        let plugin = if let Some(store) = app.task_store.take() {
            plugin.with_storage(store)
        } else {
            task_storage.configure(plugin)
        };
        plugins.register(plugin)?;
        plugins.register(RuntimeViewPlugin::new(
            udp_idle_timeout,
            app.metrics.clone(),
            readiness,
            lifecycle,
            http_max_in_flight,
            http_timeouts,
        ))?;
        // custom plugin 的 start 里 ctx.state::<RuntimeViewState>() 必须已可用，这条边不能靠注册下标
        // 在拓扑排序里打破平局来表达。
        let framework_plugins = plugins.registered_ids()?;
        plugins.register_all_after(custom, framework_plugins)?;

        let mailbox_after = plugins.registered_ids()?;
        plugins.register(MailboxPlugin::new(mailbox_after))?;
        let transport_after = plugins.registered_ids()?;
        plugins.register_with_cleanup(
            TransportPlugin::from_app(app, capabilities, transport_after),
            CleanupBarrier::Drain,
        )?;
        Ok(())
    }
}
