//! 将 `SitePolicyLayer` 与 `maintenance::guard` 接入 `HttpStage::Security` 槽位（位于 `HttpStage::ErrorPages` 内侧），
//! 使自定义错误页可接管 400/503 且 `SitePolicyLayer` 在可信代理头与 `HostGuard` 之后运行。

use super::bind::SitePolicyApplier;
use super::registrations::check_routes_and_listeners;
use crate::plugin::{PluginResult, PluginRun, PublicHttpGraphs};
use crate::server::{Runtime, RuntimeConfigParts};
use crate::App;
use parking_lot::Mutex;
use std::sync::Arc;

pub(super) fn check_configured_registrations(
    app: &App,
    config: &RuntimeConfigParts,
) -> PluginResult {
    check_routes_and_listeners(
        Some(&app.router),
        &config.repository,
        &app.http_listeners,
        &app.tcp,
        &app.udp,
        public_enabled(config),
    )
}

pub(super) fn check_configured_serve_files(app: &App, config: &RuntimeConfigParts) -> PluginResult {
    super::bind::check_serve_files(&app.router, &config.server.serve, public_enabled(config))
}

pub(super) fn public_enabled(config: &RuntimeConfigParts) -> bool {
    config
        .fabric
        .capabilities
        .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS)
}

type FallbackTransform = Box<dyn FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static>;

#[derive(Clone, Default)]
pub(super) struct FallbackSecuritySlot(Arc<Mutex<Option<FallbackTransform>>>);

impl FallbackSecuritySlot {
    pub(super) fn register(ctx: &PluginRun) -> PluginResult<Self> {
        let slot = Self::default();
        let inner = slot.clone();
        ctx.http_transform(
            kxed_core::plugin::HttpStage::Security,
            move |graphs| match inner.0.lock().take() {
                Some(apply) => apply(graphs),
                None => graphs,
            },
        )?;
        Ok(slot)
    }

    fn set(&self, apply: FallbackTransform) {
        *self.0.lock() = Some(apply);
    }
}

pub(super) fn install_outer_guards(
    runtime: &Arc<Runtime>,
    security_registered: bool,
    fallback_slot: Option<&FallbackSecuritySlot>,
    enforce_site_policy: Option<SitePolicyApplier>,
) {
    let state = runtime.plugin_state.clone();
    let apply_maintenance = move |graphs: PublicHttpGraphs| {
        let (http, ws) = graphs.into_parts();
        let (http, ws) = crate::protocol::http::maintenance::guard(&state, http, ws);
        PublicHttpGraphs::new(http, ws)
    };
    let apply_site = enforce_site_policy.map(|enforce| {
        move |graphs: PublicHttpGraphs| {
            let (http, ws) = graphs.into_parts();
            let (http, ws) = enforce(http, ws);
            PublicHttpGraphs::new(http, ws)
        }
    });
    #[cfg(feature = "security")]
    if security_registered {
        if let Some(hooks) = runtime
            .plugin_state
            .get::<kxed_plugins::security::SecurityPipelineHooks>()
        {
            hooks.set_outer(apply_maintenance);
            if let Some(site) = apply_site {
                hooks.set_after_host_guard(site);
            }
            return;
        }
    }
    #[cfg(not(feature = "security"))]
    let _ = security_registered;
    if let Some(slot) = fallback_slot {
        slot.set(Box::new(move |mut graphs| {
            if let Some(site) = apply_site {
                graphs = site(graphs);
            }
            apply_maintenance(graphs)
        }));
    }
}
