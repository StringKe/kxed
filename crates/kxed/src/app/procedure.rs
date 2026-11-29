use super::builder::set_once;
use super::App;
use kxed_core::command::RouteNames;
use kxed_runtime::procedure::{rest_route_infos, ProcedurePlugin};

impl App {
    /// 对外 procedure 的当前 API 世代，缺省为 1；破坏性改动时递增，客户端带的 `X-Kxed-Api` 低于 `rpc.min_api_version` 时返回 426。
    pub fn api_version(mut self, version: u32) -> Self {
        set_once(
            &mut self.api_version,
            version,
            "api_version",
            &mut self.startup_errors,
        );
        self
    }

    pub(crate) fn has_plugin_procedures_in(ids: &[kxed_core::plugin::PluginId]) -> bool {
        #[cfg(feature = "auth")]
        {
            ids.contains(&kxed_core::plugin::PluginId::of::<
                crate::plugins::auth::AuthPlugin,
            >())
        }
        #[cfg(not(feature = "auth"))]
        {
            let _ = ids;
            false
        }
    }

    pub(crate) fn serves_plugin_procedures(&self) -> bool {
        crate::position::builtins::ensure_linked();
        Self::has_plugin_procedures_in(&self.plugins.ids())
            || self
                .declared_plugins
                .iter()
                .any(|declared| Self::has_plugin_procedures_in(std::slice::from_ref(&declared.id)))
    }

    pub(crate) fn procedure_plugin(&self) -> ProcedurePlugin {
        self.procedure_plugin_with(self.serves_plugin_procedures())
    }

    pub(crate) fn procedure_plugin_with(&self, plugin_builtins: bool) -> ProcedurePlugin {
        crate::position::builtins::ensure_linked();
        let plugin = match self.api_version {
            Some(version) => ProcedurePlugin::new().with_api_version(version),
            None => ProcedurePlugin::new(),
        };
        plugin.with_plugin_builtins(plugin_builtins)
    }

    /// 合并应用 `Router` 命名的路由与 procedure REST 路由名（名字即 procedure 名），供 `AppCtx::route_url` 反查。
    pub(crate) fn route_names(&self) -> RouteNames {
        let rest = rest_route_infos();
        RouteNames::new(
            self.router
                .route_table()
                .iter()
                .chain(self.router.host_route_infos())
                .chain(rest.iter()),
        )
    }
}
