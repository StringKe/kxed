mod audit;
mod call_failure;
mod config;
pub(crate) mod http;
mod proxy_notice;
mod public_paths;
mod session;
#[cfg(test)]
mod tests;

pub use audit::FlyRecordAudit;
pub use call_failure::resource_error_of;
pub use config::FlyAccountConfig;
pub use session::FlyAccounts;

use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_plugin_auth::{AnonymousPaths, AuthCapability, AuthGuards};
use kxed_plugin_session::SessionCapability;
use std::sync::Arc;

pub struct FlyAccountPlugin {
    accounts: Arc<FlyAccounts>,
}

impl FlyAccountPlugin {
    pub fn new(accounts: Arc<FlyAccounts>) -> Self {
        Self { accounts }
    }
}

impl Plugin for FlyAccountPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<SessionCapability>();
        dependencies.require_capability::<AuthCapability>();
        #[cfg(feature = "security")]
        dependencies.after::<kxed_plugin_security::SecurityPlugin>();
    }

    /// 按精确路径登记 Fly 自己挂载的账户路由（它们自行校验 session），账户路由之下与前缀下应用的路由仍按 `auth.default_policy` 判定。
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        let paths = context
            .require_state::<AnonymousPaths>()
            .map_err(|_| "Fly accounts require AuthPlugin to provide AuthCapability")?;
        self.accounts
            .route_paths()
            .try_for_each(|path| paths.register_exact(&path))
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        config::check_session_cookie(probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        public_paths::check(&self.accounts, probe)
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        self.check_config(&context.process_local_probe()?)?;
        let config = context.config::<FlyAccountConfig>()?;
        let guards = context.require_state::<AuthGuards>()?;
        let guard = self
            .accounts
            .guard()
            .unwrap_or_else(|| guards.default_guard());
        let sessions = guards
            .get(guard.as_str())
            .cloned()
            .filter(|sessions| sessions.supports_sessions());
        let Some(sessions) = sessions else {
            return Err(format!(
                "Fly accounts require AuthPlugin session authentication on guard `{guard}`"
            )
            .into());
        };
        let state = context.app_state();
        let trusts_forwarded = config.trusted_proxy.resolve(&state);
        proxy_notice::warn_if_login_source_is_undeclared(config.trusted_proxy, &state);
        let livecell = context.config::<crate::LivecellSection>()?;
        let csp = crate::hardening::csp_layer(&livecell)?;
        self.accounts
            .install(sessions, config.clone(), trusts_forwarded)?;
        if let Err(error) = context.provide(self.accounts.as_ref().clone()) {
            self.accounts
                .uninstall()
                .map_err(|error| error.to_string())?;
            return Err(error);
        }
        let router = http::router(self.accounts.clone(), config.max_form_bytes).layer(csp);
        let result = context.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(router)
        });
        if result.is_err() {
            self.accounts
                .uninstall()
                .map_err(|error| error.to_string())?;
        }
        result
    }

    async fn shutdown(&mut self, _context: PluginStop) -> PluginResult {
        self.accounts
            .uninstall()
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
