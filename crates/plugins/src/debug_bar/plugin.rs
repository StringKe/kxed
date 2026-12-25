//! `DebugBarPlugin` 六阶段生命周期接线：默认关闭零开销；生产 fail-closed 强校验访问控制。

use crate::debug_bar::access::{DebugAccessCheck, derive_cookie_key};
use crate::debug_bar::config::DebugBarConfig;
use crate::debug_bar::gate::{DebugGateLayer, DebugGateState};
use crate::debug_bar::http::router;
use crate::debug_bar::layer::{arm, disarm, is_installed};
use crate::debug_bar::panels::CorePanelsContributor;
use crate::debug_bar::store::DebugStore;
use kxed_core::auth::Authorizer;
use kxed_core::command::RouteInfo;
use kxed_core::debug_trace::TraceRegistry;
use kxed_core::http::Method;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::{ConfigRepository, ProcessLocalSurface, ProcessLocalUse};
use std::sync::Arc;

/// 嵌入式页面调试条与全框架 trace 聚合插件。
/// 默认关闭时零开销、不挂中间件、不暴露端点；开启后由各插件自报面板并按查看者严格隔离展示。
#[derive(Default)]
pub struct DebugBarPlugin {
    custom_check: Option<DebugAccessCheck>,
    store: Option<Arc<DebugStore>>,
    armed: bool,
}

impl DebugBarPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注入宿主自定义的只读访问控制回调，替代默认的 Cedar `Debug::Action::"Inspect"` 检查。
    pub fn with_access_check<F>(mut self, check: F) -> Self
    where
        F: Fn(&kxed_core::request::RequestContext) -> Option<String> + Send + Sync + 'static,
    {
        self.custom_check = Some(Arc::new(check));
        self
    }
}

fn is_dev_env(env: &str) -> bool {
    let env = env.to_ascii_lowercase();
    matches!(env.as_str(), "local" | "dev" | "development" | "test")
}

impl Plugin for DebugBarPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        #[cfg(feature = "auth")]
        declaration.after::<crate::auth::AuthPlugin>();
        #[cfg(feature = "i18n")]
        declaration.after::<crate::i18n::I18nPlugin>();
        let _ = declaration;
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let config = probe.config::<DebugBarConfig>()?;
        if !config.enabled {
            return Ok(Vec::new());
        }
        Ok(vec![ProcessLocalUse::new(
            ProcessLocalSurface::Cache,
            "debug_bar stores captured request traces in process-local memory ring buffer; in a cluster each instance only sees its own requests",
        )])
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<DebugBarConfig>()?;
        if config.enabled && config.allow_anonymous_in_dev && !is_dev_env(probe.environment()) {
            return Err(PluginError::config(
                "debug_bar.allow_anonymous_in_dev cannot be true outside local/dev environment",
            ));
        }
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<DebugBarConfig>()?;
        if !config.enabled {
            return Ok(());
        }
        let is_dev = is_dev_env(probe.environment());
        if config.allow_anonymous_in_dev && !is_dev {
            return Err(PluginError::config(
                "debug_bar.allow_anonymous_in_dev cannot be true outside local/dev environment",
            ));
        }
        if !is_dev && self.custom_check.is_none() {
            #[cfg(feature = "auth")]
            let has_auth_plugin = probe.is_registered::<crate::auth::AuthPlugin>();
            #[cfg(not(feature = "auth"))]
            let has_auth_plugin = false;
            if !has_auth_plugin {
                return Err(PluginError::config(
                    "debug_bar.enabled = true outside local/dev requires an Authorizer (AuthPlugin) or DebugBarPlugin::with_access_check",
                ));
            }
        }
        #[cfg(feature = "auth")]
        if is_dev
            && config.allow_anonymous_in_dev
            && probe.is_registered::<crate::auth::AuthPlugin>()
        {
            let auth = probe.config::<crate::auth::AuthConfig>()?;
            if auth.required_paths.contains(&config.endpoint) {
                return Err(PluginError::config(format!(
                    "path {} is registered as anonymous/passthrough by a plugin and also listed in auth.required_paths: remove it from auth.required_paths",
                    config.endpoint
                )));
            }
        }
        Ok(())
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let cfg = config.config::<DebugBarConfig>()?;
        if !cfg.enabled {
            return Ok(Vec::new());
        }
        let base = cfg.endpoint.as_str();
        Ok(vec![
            RouteInfo::http([Method::GET, Method::DELETE], format!("{base}/traces")),
            RouteInfo::http([Method::GET], format!("{base}/traces/{{id}}")),
            RouteInfo::http([Method::POST], format!("{base}/activate")),
            RouteInfo::http([Method::POST], format!("{base}/deactivate")),
            RouteInfo::http([Method::GET], format!("{base}/i18n")),
            RouteInfo::http([Method::GET], format!("{base}/assets/kxed-debug.js")),
            RouteInfo::http([Method::GET], format!("{base}/assets/panels.js")),
            RouteInfo::http([Method::GET], format!("{base}/assets/kxed-debug.css")),
        ])
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let config = ctx.config::<DebugBarConfig>()?;
        if !config.enabled {
            return Ok(());
        }
        let repo = ctx.config_repository()?;
        let is_dev = is_dev_env(repo.environment());
        if config.allow_anonymous_in_dev && !is_dev {
            return Err(PluginError::config(
                "debug_bar.allow_anonymous_in_dev is forbidden outside local/dev",
            ));
        }
        #[cfg(feature = "auth")]
        if is_dev
            && config.allow_anonymous_in_dev
            && let Some(registry) = ctx.app_state().get::<crate::auth::AnonymousPaths>()
        {
            registry.register(&config.endpoint)?;
        }
        ctx.register_trace_contributor(Arc::new(CorePanelsContributor))?;
        let store = ctx.provide(DebugStore::new(config.max_traces, config.ttl))?;
        self.store = Some(store);
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let Some(store) = self.store.clone() else {
            return Ok(());
        };
        let config = ctx.config::<DebugBarConfig>()?;
        let repo = ctx.config_repository()?;
        let is_dev = is_dev_env(repo.environment());

        if !is_installed() {
            tracing::warn!(
                "debug_bar is enabled but DebugTracingLayer is not installed; spans and logs will not be captured unless kxed::logging or kxed_plugins::debug_bar::layer() is registered"
            );
        }

        let registry = TraceRegistry::for_state(&ctx.app_state())?;
        let cookie_key = derive_cookie_key(&ctx.app_state());
        let gate_state = Arc::new(DebugGateState {
            config,
            store,
            registry,
            is_dev,
            custom_check: self.custom_check.clone(),
            cookie_key,
        });

        let routes = router(gate_state.clone());
        let layer = DebugGateLayer::new(gate_state);
        ctx.http_request_hook(move |graphs| graphs.merge_main(routes).layer_all(layer))?;

        arm();
        self.armed = true;
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        if self.store.is_none() {
            return Ok(());
        }
        let repo = ctx.config_repository()?;
        let is_dev = is_dev_env(repo.environment());
        let has_authorizer = ctx.app_state().contains::<Arc<dyn Authorizer>>()
            || ctx.app_state().contains::<Box<dyn Authorizer>>();

        if !is_dev && self.custom_check.is_none() && !has_authorizer {
            return Err(PluginError::config(
                "debug_bar.enabled = true outside local/dev requires an Authorizer (Cedar) or DebugBarPlugin::with_access_check",
            ));
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if self.armed {
            disarm();
            self.armed = false;
        }
        Ok(())
    }
}
