mod clock;
#[cfg(test)]
mod clock_tests;
mod error;
mod limits;
mod log_capture;
mod request_scope;
mod return_paths;
mod running;
mod ws_mount;

pub use clock::TestClock;
pub use error::PluginHarnessError;
pub use limits::{
    EVENT_LIMIT, STORAGE_SETTLE, UNTESTED_DEADLINE, UNTESTED_LEASE, geometric_midpoint,
};
pub use log_capture::{CapturedLogs, pin_callsite_interest};
pub use return_paths::HOSTILE_RETURN_PATHS;
pub use running::RunningPluginHarness;

use crate::http::Router;
use crate::plugin::{Plugin, PluginBundle, PluginManager, PluginRegistry, PluginResult};
use crate::{ConfigError, ConfigLoader, ConfigSection, ProcessTopology, WsRoute, WsRoutes};
use request_scope::install_request_context;
use serde::Serialize;
use std::time::Duration;

type InitialState = Box<dyn FnOnce(&mut PluginManager) -> PluginResult + Send>;

#[cfg(feature = "testing")]
impl ConfigLoader {
    #[doc(hidden)]
    pub fn disable_plugin_for_test<P: Plugin>(mut self, key: &'static str) -> Self {
        let entry = (crate::plugin::PluginId::of::<P>(), key);
        if !self.disabled_in_tests.contains(&entry) {
            self.disabled_in_tests.push(entry);
        }
        self
    }

    #[doc(hidden)]
    pub fn apply_test_overrides(
        mut self,
        readers: impl FnOnce() -> Vec<crate::plugin::PluginId>,
    ) -> Self {
        if self.disabled_in_tests.is_empty() {
            return self;
        }
        let readers = readers();
        for (plugin, key) in std::mem::take(&mut self.disabled_in_tests) {
            if readers.contains(&plugin) {
                self = self
                    .with_override(key, false)
                    .expect("the built-in test overrides are valid");
            }
        }
        self
    }
}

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

    pub fn environment(mut self, environment: impl Into<String>) -> Self {
        self.config = self
            .config
            .and_then(|loader| loader.environment(environment));
        self
    }

    pub fn plugin<P>(mut self, plugin: P) -> Self
    where
        P: Plugin,
    {
        self.plugins.register(plugin);
        self
    }

    pub fn bundle<B>(mut self, bundle: B) -> Self
    where
        B: PluginBundle,
    {
        self.plugins.register_bundle(bundle);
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

    /// facade 在真实进程里注入 ProcessTopology，harness 默认按 N=1 注入同一份 framework state，让依赖它自我诊断的 plugin 在测试里也能 require 而不是退化成 Option 默认值。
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
        manager.provide_framework_state(crate::command::StatSections::default())?;
        manager.provide_framework_state(crate::ManagementRoutes::default())?;
        manager.provide_framework_state(crate::ExtraHttpListeners::default())?;
        manager.provide_framework_state(crate::plugin::BackgroundDrain::new())?;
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

impl Default for PluginHarness {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod request_scope_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ws_mount_tests;
