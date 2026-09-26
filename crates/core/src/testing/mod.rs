mod error;
mod running;
mod ws_mount;

pub use error::PluginHarnessError;
pub use running::RunningPluginHarness;

use crate::plugin::{Plugin, PluginManager, PluginRegistry, PluginResult};
use crate::{
    ConfigError, ConfigLoader, ConfigSection, ProcessTopology, RequestContext, WsRoute, WsRoutes,
};
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

type InitialState = Box<dyn FnOnce(&mut PluginManager) -> PluginResult + Send>;

#[must_use = "a plugin harness does nothing until boot is awaited"]
pub struct PluginHarness {
    config: Result<ConfigLoader, ConfigError>,
    plugins: PluginRegistry,
    initial_state: Vec<InitialState>,
    topology: ProcessTopology,
    shutdown_timeout: Duration,
}

impl PluginHarness {
    pub fn new() -> Self {
        Self {
            config: Ok(ConfigLoader::testing()),
            plugins: PluginRegistry::new(),
            initial_state: Vec::new(),
            topology: ProcessTopology::default(),
            shutdown_timeout: Duration::from_secs(2),
        }
    }

    pub fn config<T>(mut self, section: T) -> Self
    where
        T: ConfigSection + Serialize,
    {
        self.config = self
            .config
            .and_then(|loader| loader.with_override(T::NAMESPACE, section));
        self
    }

    pub fn config_override<T>(mut self, path: &str, value: T) -> Self
    where
        T: Serialize,
    {
        self.config = self
            .config
            .and_then(|loader| loader.with_override(path, value));
        self
    }

    pub fn plugin<P>(mut self, plugin: P) -> Self
    where
        P: Plugin,
    {
        self.plugins.register(plugin);
        self
    }

    pub fn register_all(mut self, plugins: PluginRegistry) -> Self {
        self.plugins.extend(plugins);
        self
    }

    pub fn state<T>(mut self, value: T) -> Self
    where
        T: Send + Sync + 'static,
    {
        self.initial_state
            .push(Box::new(move |manager| manager.provide(value).map(|_| ())));
        self
    }

    /// facade 在真实进程里注入 ProcessTopology，harness 默认按 N=1 注入同一份 framework state，
    /// 让依赖它自我诊断的 plugin 在测试里也能 require 而不是退化成 Option 默认值。
    pub fn topology(mut self, topology: ProcessTopology) -> Self {
        self.topology = topology;
        self
    }

    pub fn shutdown_timeout(mut self, timeout: Duration) -> Self {
        self.shutdown_timeout = timeout;
        self
    }

    pub async fn boot(self) -> Result<RunningPluginHarness, PluginHarnessError> {
        let (manager, ws_routes) = self.boot_manager().await?;
        Ok(RunningPluginHarness::new(manager, ws_routes))
    }

    pub async fn boot_http(
        self,
        http: Router,
        websocket: Option<Router>,
    ) -> Result<RunningPluginHarness, PluginHarnessError> {
        let (mut manager, ws_routes) = self.boot_manager().await?;
        let pipeline = match manager.seal_http_pipeline_for_testing() {
            Ok(pipeline) => pipeline,
            Err(primary) => return Err(fail_after_start(&mut manager, primary).await),
        };
        let built = crate::catch_route_conflict(|| {
            let (http, websocket) = match websocket {
                Some(websocket) => (http, Some(ws_mount::mount_ws_routes(websocket, &ws_routes))),
                None => (ws_mount::mount_ws_routes(http, &ws_routes), None),
            };
            pipeline
                .apply(crate::plugin::PublicHttpGraphs::new(http, websocket))
                .into_parts()
        });
        let graphs = match built {
            Ok(graphs) => graphs,
            Err(panic) => {
                let conflict = crate::plugin::PluginError::message(format!(
                    "public HTTP route graph construction panicked: {panic}"
                ));
                return Err(fail_after_start(&mut manager, conflict).await);
            }
        };
        if crate::claims_reserved_http_path(&graphs.0) {
            let claimed = crate::plugin::PluginError::message(
                "a plugin transform claimed a reserved path: /healthz, /readyz, and /metrics are reserved by kxed",
            );
            return Err(fail_after_start(&mut manager, claimed).await);
        }
        Ok(RunningPluginHarness::with_http(manager, graphs, ws_routes))
    }

    /// 与 facade 的 Transport 一样在全部 `start` 之后、第一个 `ready` 之前 seal 一次 WebSocket 路由表：
    /// 在 `ready` 里才注册路由的 plugin 在 harness 下与真实进程一样启动失败。
    async fn boot_manager(self) -> Result<(PluginManager, Vec<WsRoute>), PluginHarnessError> {
        let repository = self.config?.load()?;
        let mut manager = PluginManager::new();
        manager.set_shutdown_timeout(self.shutdown_timeout);
        manager.provide_framework_state(repository)?;
        manager.provide_framework_state(self.topology)?;
        manager.provide_framework_state(WsRoutes::default())?;
        for provide in self.initial_state {
            provide(&mut manager)?;
        }
        manager.register_all(self.plugins)?;
        manager.build()?;
        manager.start().await?;
        let sealed = manager
            .app_state()
            .require::<WsRoutes>()
            .and_then(|routes| routes.seal());
        let ws_routes = match sealed {
            Ok(routes) => routes,
            Err(primary) => return Err(fail_after_start(&mut manager, primary).await),
        };
        manager.ready().await?;
        Ok((manager, ws_routes))
    }
}

/// start 之后的失败要先把已启动的 plugin 收尾，只靠 manager 的 Drop 会留下一个没人等待的后台 shutdown。
async fn fail_after_start(
    manager: &mut PluginManager,
    primary: crate::plugin::PluginError,
) -> PluginHarnessError {
    let error = match manager.shutdown().await {
        Ok(()) => primary,
        Err(cleanup) => crate::plugin::PluginError::Rollback {
            primary: Box::new(primary),
            errors: vec![cleanup],
        },
    };
    error.into()
}

#[derive(Clone)]
struct HarnessRequestState {
    app: crate::plugin::AppState,
    next_request_id: Arc<AtomicU64>,
}

impl HarnessRequestState {
    fn new(app: crate::plugin::AppState) -> Self {
        Self {
            app,
            next_request_id: Arc::new(AtomicU64::new(1)),
        }
    }
}

pub(super) fn install_request_context(
    app: crate::plugin::AppState,
    http: Router,
    websocket: Option<Router>,
) -> (Router, Option<Router>) {
    let state = HarnessRequestState::new(app);
    let layer = axum::middleware::from_fn_with_state(state, request_context);
    (
        http.layer(layer.clone()),
        websocket.map(|router| router.layer(layer)),
    )
}

async fn request_context(
    State(state): State<HarnessRequestState>,
    mut request: Request,
    next: Next,
) -> Response {
    let context = match request.extensions().get::<RequestContext>() {
        Some(context) => context.clone(),
        None => {
            let id = state.next_request_id.fetch_add(1, Ordering::Relaxed);
            let context = RequestContext::new(format!("plugin-harness-{id}"), state.app);
            request.extensions_mut().insert(context.clone());
            context
        }
    };
    crate::audit::within_request(context, next.run(request)).await
}

impl Default for PluginHarness {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod reserved_path_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ws_mount_tests;
#[cfg(test)]
mod ws_route_tests;
