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

    pub(crate) fn has_plugin_procedures_in(_ids: &[kxed_core::plugin::PluginId]) -> bool {
        false
    }

    pub(crate) fn registry_serves_plugin_procedures(
        registry: &crate::plugin::PluginRegistry,
    ) -> bool {
        Self::has_plugin_procedures_in(&registry.ids())
    }

    pub(crate) fn serves_plugin_procedures(&self) -> bool {
        crate::position::builtins::ensure_linked();
        Self::registry_serves_plugin_procedures(&self.plugins)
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

#[cfg(all(test, feature = "auth"))]
mod tests {
    use super::App;
    use crate::plugins::auth::{
        AuthError, AuthPlugin, AuthSessionValidator, MemoryAuthStore, StoredAuthSession,
    };

    struct AlwaysValid;

    impl AuthSessionValidator for AlwaysValid {
        async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
            Ok(true)
        }
    }

    #[test]
    fn auth_plugin_does_not_activate_plugin_procedures() {
        let app = App::new().plugin(AuthPlugin::new());
        assert!(!app.serves_plugin_procedures());

        let custom_store =
            AuthPlugin::new().with_store(MemoryAuthStore::new(8).unwrap(), AlwaysValid);
        let app = App::new().plugin(custom_store);
        assert!(!app.serves_plugin_procedures());
    }
}
