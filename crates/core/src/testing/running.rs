use crate::http::Router;
use crate::plugin::{
    AppState, LifecyclePhase, Plugin, PluginId, PluginLifecycle, PluginManager, PluginReadiness,
    PluginResult, PluginStatus,
};
use crate::{AppCtx, ConfigError, ConfigRepository, ConfigSection, WsRoute};
use std::sync::Arc;

#[must_use = "a running plugin harness must be shut down explicitly"]
pub struct RunningPluginHarness {
    manager: PluginManager,
    app: AppCtx,
    http: Option<Router>,
    websocket: Option<Router>,
    ws_routes: Vec<WsRoute>,
    shutdown_complete: bool,
}

impl RunningPluginHarness {
    pub(super) fn new(manager: PluginManager, ws_routes: Vec<WsRoute>) -> Self {
        Self {
            app: AppCtx::new(manager.app_state()),
            manager,
            http: None,
            websocket: None,
            ws_routes,
            shutdown_complete: false,
        }
    }

    pub(super) fn with_http(
        manager: PluginManager,
        graphs: (Router, Option<Router>),
        ws_routes: Vec<WsRoute>,
    ) -> Self {
        let app = manager.app_state();
        let (http, websocket) = super::install_request_context(app, graphs.0, graphs.1);
        Self {
            app: AppCtx::new(manager.app_state()),
            manager,
            http: Some(http),
            websocket,
            ws_routes,
            shutdown_complete: false,
        }
    }

    pub fn app_state(&self) -> AppState {
        self.manager.app_state()
    }

    /// 没有 request scope 的应用上下文，与后台任务拿到的相同。
    pub fn app(&self) -> &AppCtx {
        &self.app
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.manager.app_state().get::<T>()
    }

    pub fn require_state<T>(&self) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.manager.app_state().require::<T>()
    }

    pub fn config_repository(&self) -> Result<Arc<ConfigRepository>, ConfigError> {
        self.state::<ConfigRepository>()
            .ok_or(ConfigError::Unavailable)
    }

    pub fn config<T>(&self) -> Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        self.config_repository()?.config::<T>()
    }

    pub fn readiness(&self) -> PluginReadiness {
        self.manager.readiness()
    }

    pub fn statuses(&self) -> Vec<PluginStatus> {
        self.manager.readiness().statuses()
    }

    pub fn status<P>(&self) -> Option<PluginStatus>
    where
        P: Plugin,
    {
        let plugin = PluginId::of::<P>().name();
        self.statuses()
            .into_iter()
            .find(|status| status.plugin == plugin)
    }

    pub fn lifecycle(&self) -> PluginLifecycle {
        self.manager.lifecycle()
    }

    pub fn lifecycle_phase(&self) -> LifecyclePhase {
        self.manager.lifecycle().phase()
    }

    pub fn http(&self) -> Option<Router> {
        self.http.clone()
    }

    pub fn websocket(&self) -> Option<Router> {
        self.websocket.clone()
    }

    /// start 之后 seal 出来的 plugin WebSocket 路由，按注册顺序返回。
    pub fn ws_routes(&self) -> &[WsRoute] {
        &self.ws_routes
    }

    pub fn ws_route_paths(&self) -> Vec<&str> {
        self.ws_routes
            .iter()
            .map(|route| route.path.as_str())
            .collect()
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown_complete
    }

    pub async fn shutdown(&mut self) -> PluginResult {
        if self.shutdown_complete {
            return Ok(());
        }
        let result = self.manager.shutdown().await;
        self.http = None;
        self.websocket = None;
        self.shutdown_complete = true;
        result
    }
}

impl Drop for RunningPluginHarness {
    fn drop(&mut self) {
        if self.shutdown_complete {
            return;
        }
        self.manager.begin_shutdown();
        if !std::thread::panicking() {
            panic!("RunningPluginHarness must be shut down explicitly");
        }
    }
}
