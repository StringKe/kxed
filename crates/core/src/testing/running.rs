use crate::plugin::{
    AppState, LifecyclePhase, Plugin, PluginId, PluginLifecycle, PluginManager, PluginReadiness,
    PluginResult, PluginStatus,
};
use crate::{ConfigError, ConfigRepository, ConfigSection};
use axum::Router;
use std::sync::Arc;

#[must_use = "a running plugin harness must be shut down explicitly"]
pub struct RunningPluginHarness {
    manager: PluginManager,
    http: Option<Router>,
    websocket: Option<Router>,
    shutdown_complete: bool,
}

impl RunningPluginHarness {
    pub(super) fn new(manager: PluginManager) -> Self {
        Self {
            manager,
            http: None,
            websocket: None,
            shutdown_complete: false,
        }
    }

    pub(super) fn with_http(manager: PluginManager, graphs: (Router, Option<Router>)) -> Self {
        let app = manager.app_state();
        let (http, websocket) = super::install_request_context(app, graphs.0, graphs.1);
        Self {
            manager,
            http: Some(http),
            websocket,
            shutdown_complete: false,
        }
    }

    pub fn app_state(&self) -> AppState {
        self.manager.app_state()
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
        self.config_repository()?.section::<T>()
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
