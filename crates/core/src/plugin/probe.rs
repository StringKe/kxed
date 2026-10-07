use super::{AppState, Plugin, PluginError, PluginId, PluginResult};
use crate::{ConfigRepository, ConfigSection};
use std::sync::Arc;

/// [`Plugin::process_local_surfaces`] 的输入：配置与本 App 注册了哪些 plugin。
/// `auto` 后端是否落在共享实现取决于 `RedisPlugin` 是否注册，只看配置判断不了。
#[derive(Clone)]
pub struct ProcessLocalProbe {
    config: ConfigRepository,
    plugins: Arc<[PluginId]>,
}

/// manager 在 build 前写入的注册清单，start 阶段的 probe 据此与预检看到同一组 plugin。
pub(crate) struct RegisteredPlugins(pub(crate) Arc<[PluginId]>);

impl ProcessLocalProbe {
    pub fn new(config: ConfigRepository, plugins: Vec<PluginId>) -> Self {
        Self {
            config,
            plugins: plugins.into(),
        }
    }

    pub(crate) fn from_state(state: &AppState) -> PluginResult<Self> {
        let config = state.require::<ConfigRepository>()?.as_ref().clone();
        let plugins = state
            .get::<RegisteredPlugins>()
            .map_or_else(|| Arc::from([]), |registered| registered.0.clone());
        Ok(Self { config, plugins })
    }

    pub fn config<T>(&self) -> PluginResult<Arc<T>>
    where
        T: ConfigSection,
    {
        self.config
            .section::<T>()
            .map_err(|error| PluginError::message(error.to_string()))
    }

    pub fn registered<P: Plugin>(&self) -> bool {
        self.plugins.contains(&PluginId::of::<P>())
    }
}
