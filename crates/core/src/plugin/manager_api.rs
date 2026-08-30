use super::lifecycle::{ManagerState, PluginManager};
use super::{
    AppState, CleanupBarrier, Plugin, PluginLifecycle, PluginReadiness, PluginRegistry,
    PluginResult,
};
use crate::request::HttpPipelineRegistry;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OwnedMutexGuard;

impl PluginManager {
    /// 创建处于 registration 阶段的独立 composition root。
    pub fn new() -> Self {
        Self {
            registry: Some(PluginRegistry::new()),
            nodes: Vec::new(),
            order: Vec::new(),
            started: Vec::new(),
            state: ManagerState::Registering,
            app_state: AppState::default(),
            readiness: PluginReadiness::default(),
            lifecycle: PluginLifecycle::default(),
            http: HttpPipelineRegistry::default(),
            shutdown_timeout: Duration::from_secs(12),
            drop_guard: true,
            app_guard: None,
        }
    }

    /// 向 dependency graph 注册一个 Plugin。
    pub fn register<P: Plugin>(&mut self, plugin: P) -> PluginResult<&mut Self> {
        self.ensure(ManagerState::Registering, "register")?;
        self.registry
            .as_mut()
            .expect("registry exists while registering")
            .try_register(plugin)?;
        Ok(self)
    }

    #[doc(hidden)]
    pub fn register_with_cleanup<P: Plugin>(
        &mut self,
        plugin: P,
        cleanup: CleanupBarrier,
    ) -> PluginResult<&mut Self> {
        self.ensure(ManagerState::Registering, "register")?;
        self.registry
            .as_mut()
            .expect("registry exists while registering")
            .try_register_with_cleanup(plugin, cleanup)?;
        Ok(self)
    }

    /// 把 registry 中的 Plugin 追加到同一个 dependency graph。
    pub fn register_all(&mut self, registry: PluginRegistry) -> PluginResult<&mut Self> {
        self.ensure(ManagerState::Registering, "register")?;
        self.registry
            .as_mut()
            .expect("registry exists while registering")
            .extend(registry);
        Ok(self)
    }

    #[doc(hidden)]
    pub fn registered_ids(&self) -> PluginResult<Vec<super::PluginId>> {
        self.ensure(ManagerState::Registering, "inspect registrations")?;
        Ok(self
            .registry
            .as_ref()
            .expect("registry exists while registering")
            .ids())
    }

    #[doc(hidden)]
    pub fn hold_app_guard(&mut self, guard: OwnedMutexGuard<()>) -> PluginResult {
        self.ensure(ManagerState::Registering, "hold app guard")?;
        if self.app_guard.is_some() {
            return Err(super::PluginError::message(
                "application lifecycle guard is already installed",
            ));
        }
        self.app_guard = Some(guard);
        Ok(())
    }

    #[doc(hidden)]
    pub fn provide_framework_state<T>(&mut self, value: T) -> PluginResult
    where
        T: Send + Sync + 'static,
    {
        self.ensure(ManagerState::Registering, "provide framework state")?;
        self.app_state.insert("kxed", value)?;
        Ok(())
    }

    pub fn app_state(&self) -> AppState {
        self.app_state.clone()
    }

    pub fn readiness(&self) -> PluginReadiness {
        self.readiness.clone()
    }

    pub fn lifecycle(&self) -> PluginLifecycle {
        self.lifecycle.clone()
    }

    /// 在 build 前向 composition root 注入共享 typed state。
    /// 返回的 `Arc` 与 Plugin context 读取到的实例相同，不复制 value。
    pub fn provide<T>(&mut self, value: T) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.ensure(ManagerState::Registering, "provide state")?;
        self.app_state.insert("assembly", value)
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn seal_http_pipeline_for_testing(&self) -> PluginResult<super::SealedHttpPipeline> {
        self.ensure(ManagerState::Ready, "seal HTTP pipeline for testing")?;
        self.http.seal()
    }

    #[doc(hidden)]
    pub fn set_shutdown_timeout(&mut self, timeout: Duration) {
        self.shutdown_timeout = timeout;
    }
}

impl Default for PluginManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    include!("manager_tests.rs");
}
