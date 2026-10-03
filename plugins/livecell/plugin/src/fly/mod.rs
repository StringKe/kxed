mod audit;
mod config;
mod http;
mod session;
#[cfg(test)]
mod tests;

pub use audit::FlyRecordAudit;
pub use config::FlyAccountConfig;
pub use session::FlyAccounts;

use kxed_core::plugin::{
    HttpStage, Plugin, PluginDependencies, PluginFuture, PluginShutdown, PluginStart,
};
use kxed_plugin_auth::{AuthCapability, AuthGuards};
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
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require_capability::<SessionCapability>();
        dependencies.require_capability::<AuthCapability>();
    }

    fn start<'a>(&'a mut self, context: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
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
            self.accounts.install(sessions, config.clone())?;
            if let Err(error) = context.provide(self.accounts.as_ref().clone()) {
                self.accounts
                    .uninstall()
                    .map_err(|error| error.to_string())?;
                return Err(error);
            }
            let router = http::router(self.accounts.clone(), config.max_form_bytes);
            let result = context.http_transform(HttpStage::ApplicationHooks, move |graphs| {
                graphs.merge_main(router)
            });
            if result.is_err() {
                self.accounts
                    .uninstall()
                    .map_err(|error| error.to_string())?;
            }
            result
        })
    }

    fn shutdown<'a>(&'a mut self, _context: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.accounts
                .uninstall()
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }
}
