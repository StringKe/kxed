use crate::plugin::{AppState, PluginError, PluginResult};
use std::sync::Arc;

pub struct PluginBuild {
    plugin: &'static str,
    state: AppState,
}

impl PluginBuild {
    pub fn provide<T>(&mut self, value: T) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.state.insert(self.plugin, value)
    }

    /// 缺少时返回 `PluginError`，与 handler 侧返回 `Option` 的 `AppCtx::state` 区分。
    pub fn require_state<T>(&self) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.state.require::<T>()
    }

    pub fn app_state(&self) -> AppState {
        self.state.clone()
    }

    pub fn config<T>(&self) -> PluginResult<Arc<T>>
    where
        T: crate::ConfigSection,
    {
        self.config_repository()?
            .config::<T>()
            .map_err(PluginError::from)
    }

    pub fn config_repository(&self) -> PluginResult<Arc<crate::ConfigRepository>> {
        self.state.require::<crate::ConfigRepository>()
    }

    pub fn process_local_probe(&self) -> PluginResult<crate::plugin::ProcessLocalProbe> {
        crate::plugin::ProcessLocalProbe::from_state(&self.state)
    }

    /// 向进程内 [`crate::debug_trace::TraceRegistry`] 注册本插件自报的 trace 面板与聚合器。
    pub fn register_trace_contributor(
        &mut self,
        contributor: Arc<dyn crate::debug_trace::TraceContributor>,
    ) -> PluginResult {
        crate::debug_trace::TraceRegistry::for_state(&self.state)?.register(contributor);
        Ok(())
    }

    pub(crate) fn new(plugin: &'static str, state: AppState) -> Self {
        Self { plugin, state }
    }
}
