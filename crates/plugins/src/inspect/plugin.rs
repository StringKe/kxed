use crate::inspect::InspectConfig;
use crate::inspect::http::{InspectHttpState, PANELS_PATH, REQUESTS_PATH, router};
use crate::inspect::layer::{arm, disarm, installed};
use crate::inspect::mcp::MCP_PATH;
use crate::inspect::panels::{InspectedPanels, trace_middleware};
use crate::inspect::store::InspectedRequests;
use kxed_core::command::RouteInfo;
use kxed_core::debug_trace::TraceRegistry;
use kxed_core::http::Method;
use kxed_core::http::extract::Request;
use kxed_core::http::middleware::{Next, from_fn};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::{ConfigRepository, ManagementRoutes};
use std::sync::Arc;
use tracing::level_filters::{LevelFilter, STATIC_MAX_LEVEL};

/// 把最近 `inspect.max_entries` 个业务请求的摘要与 `TraceRegistry` 诊断面板数据记在本进程内存里，在运维端口提供 `GET /inspect/requests`、`GET /inspect/panels` 与 `POST /inspect/mcp`。
/// release 构建只在 `inspect.enabled = true` 时记录；关闭时不提供 state、不挂路由，Layer 的过滤器挡下全部事件。
#[derive(Default)]
pub struct InspectPlugin {
    requests: Option<Arc<InspectedRequests>>,
    panels: Option<Arc<InspectedPanels>>,
}

impl InspectPlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for InspectPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        #[cfg(feature = "debug-bar")]
        declaration.after::<crate::debug_bar::DebugBarPlugin>();
        let _ = declaration;
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<InspectConfig>().map(drop)
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let config = config.config::<InspectConfig>()?;
        Ok(match config.is_enabled() {
            true => vec![
                RouteInfo::management([Method::GET], REQUESTS_PATH),
                RouteInfo::management([Method::GET], PANELS_PATH),
                RouteInfo::management([Method::POST], MCP_PATH),
            ],
            false => Vec::new(),
        })
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let config = ctx.config::<InspectConfig>()?;
        if !config.is_enabled() {
            tracing::info!(
                "inspect is off: set inspect.enabled = true to record requests in a release build"
            );
            return Ok(());
        }
        let requests = ctx.provide(InspectedRequests::new(config.max_entries))?;
        let panels = ctx.provide(InspectedPanels::new(config.max_entries))?;
        self.requests = Some(requests);
        self.panels = Some(panels);
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let (Some(requests), Some(panels)) = (self.requests.clone(), self.panels.clone()) else {
            return Ok(());
        };
        let trace_registry = TraceRegistry::for_state(&ctx.app_state())?;
        let routes = ctx.require_state::<ManagementRoutes>()?;
        routes.merge(router(InspectHttpState {
            requests: requests.clone(),
            trace_registry: trace_registry.clone(),
            panels: panels.clone(),
        }))?;
        let hook_registry = trace_registry.clone();
        let hook_panels = panels.clone();
        ctx.http_request_hook(move |graphs| {
            let layer = from_fn(move |request: Request, next: Next| {
                trace_middleware(hook_registry.clone(), hook_panels.clone(), request, next)
            });
            graphs.map_main(|router| router.layer(layer))
        })?;
        if !installed() {
            tracing::warn!(
                "inspect is on but its tracing layer is not installed, so no request is recorded; use kxed::logging or add kxed_plugins::inspect::layer() to the subscriber"
            );
        }
        if STATIC_MAX_LEVEL < LevelFilter::TRACE {
            tracing::warn!(max_level = %STATIC_MAX_LEVEL, "inspect is on but a tracing max_level_* or release_max_level_* feature compiles out TRACE events, so no request is recorded");
        }
        arm(requests);
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(requests) = &self.requests {
            disarm(requests);
        }
        Ok(())
    }
}
