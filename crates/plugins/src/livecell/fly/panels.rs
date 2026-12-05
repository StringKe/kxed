//! `FlyAccountPlugin::with_panels_ctx`：在 `Plugin::start()` 阶段将已就绪的 `AppCtx` 直接交给面板工厂闭包，
//! 使业务面板可直接 `ctx.db()?`、`ctx.state::<T>()`，无需用 `Arc<OnceLock<AppState>>` 偷渡状态。

use super::{FlyAccountPlugin, FlyAccounts};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::AppCtx;
use std::sync::Arc;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

pub(super) type PanelsCtx =
    Box<dyn FnOnce(Arc<FlyAccounts>, AppCtx) -> Result<(), BoxError> + Send>;

impl FlyAccountPlugin {
    /// 账户就绪后在 `Plugin::start()` 阶段注册 Panel 与业务 Resource，直接传入已就绪的 [`AppCtx`]，
    /// 使业务面板可直接 `ctx.db()?`、`ctx.state::<T>()`，无需使用 `OnceLock` 跨插件生命周期偷渡状态。
    pub fn with_panels_ctx(
        mut self,
        register: impl FnOnce(Arc<FlyAccounts>, AppCtx) -> Result<(), BoxError> + Send + 'static,
    ) -> Self {
        self.panels_ctx = Some(Box::new(register));
        self
    }
}

pub(super) async fn run_panels_ctx(
    plugin: &mut FlyAccountPlugin,
    register: PanelsCtx,
    context: &PluginRun,
) -> PluginResult {
    let app_ctx = AppCtx::new(context.app_state());
    let accounts = plugin.accounts.clone();
    #[cfg(feature = "livecell-fly-seaorm")]
    let outcome = super::export::collect(context, &plugin.transfers, None, || {
        register(accounts, app_ctx)
            .map_err(|error| PluginError::message(format!("Fly panels: {error}")))
    })
    .await;
    #[cfg(not(feature = "livecell-fly-seaorm"))]
    let outcome = register(accounts, app_ctx)
        .map_err(|error| PluginError::message(format!("Fly panels: {error}")));
    if outcome.is_err() {
        let _ = plugin.accounts.uninstall();
        if let Some(guard) = plugin.bound_guard.take() {
            if let Ok(service) = plugin.accounts.service() {
                let _ = service.clear_guard(&guard);
            }
        }
    }
    outcome
}
