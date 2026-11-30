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

    /// 仅在显式注册了内置账户接口插件（`AccountApiPlugin`）时凭类型列表激活内置密码登录 procedure；
    /// `AuthPlugin` 自身不再隐式激活，只有调用 `AuthPlugin::with_accounts()` 时经 [`Self::registry_serves_plugin_procedures`] 激活。
    pub(crate) fn has_plugin_procedures_in(ids: &[kxed_core::plugin::PluginId]) -> bool {
        #[cfg(all(
            feature = "auth",
            any(
                feature = "auth-sqlite",
                feature = "auth-postgres",
                feature = "auth-mysql",
                feature = "seaorm-sqlite",
                feature = "seaorm-postgres",
                feature = "seaorm-mysql"
            )
        ))]
        {
            ids.contains(&kxed_core::plugin::PluginId::of::<
                crate::plugins::auth::AccountApiPlugin,
            >())
        }
        #[cfg(not(all(
            feature = "auth",
            any(
                feature = "auth-sqlite",
                feature = "auth-postgres",
                feature = "auth-mysql",
                feature = "seaorm-sqlite",
                feature = "seaorm-postgres",
                feature = "seaorm-mysql"
            )
        )))]
        {
            let _ = ids;
            false
        }
    }

    pub(crate) fn registry_serves_plugin_procedures(
        registry: &crate::plugin::PluginRegistry,
    ) -> bool {
        if Self::has_plugin_procedures_in(&registry.ids()) {
            return true;
        }
        #[cfg(feature = "auth")]
        {
            registry_has_builtin_accounts(registry)
        }
        #[cfg(not(feature = "auth"))]
        {
            false
        }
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

#[cfg(feature = "auth")]
fn registry_has_builtin_accounts(registry: &crate::plugin::PluginRegistry) -> bool {
    use std::sync::OnceLock;
    static EMPTY: OnceLock<Option<kxed_core::ConfigRepository>> = OnceLock::new();
    let Some(config) = EMPTY.get_or_init(|| {
        kxed_core::ConfigLoader::new()
            .read_files(false)
            .read_dotenv(false)
            .read_process_environment(false)
            .load()
            .ok()
    }) else {
        return false;
    };
    kxed_core::plugin::ProcessLocalProbe::new(config.clone(), Vec::new())
        .with_published(registry.published())
        .published::<crate::plugins::auth::BuiltinAccountsCapability>()
        .next()
        .is_some()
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
    fn auth_plugin_without_accounts_does_not_activate_plugin_procedures() {
        let bare = AuthPlugin::new();
        assert!(!bare.uses_builtin_accounts());
        let app = App::new().plugin(bare);
        assert!(!app.serves_plugin_procedures());

        let custom_store =
            AuthPlugin::new().with_store(MemoryAuthStore::new(8).unwrap(), AlwaysValid);
        assert!(!custom_store.uses_builtin_accounts());
        let app = App::new().plugin(custom_store);
        assert!(!app.serves_plugin_procedures());
    }

    #[cfg(any(
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    ))]
    #[test]
    fn builtin_accounts_or_account_api_plugin_activates_plugin_procedures() {
        use crate::plugins::auth::AccountApiPlugin;

        let with_accounts = AuthPlugin::new().with_accounts();
        assert!(with_accounts.uses_builtin_accounts());
        let app = App::new().plugin(with_accounts);
        assert!(app.serves_plugin_procedures());

        let with_api = App::new().plugin(AccountApiPlugin::new("/api/auth"));
        assert!(with_api.serves_plugin_procedures());

        let declared_api = App::new().declare_plugin::<AccountApiPlugin>();
        assert!(declared_api.serves_plugin_procedures());
    }
}
