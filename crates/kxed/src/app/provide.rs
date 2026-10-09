use super::builder::{set_once, StateProvider};
use super::App;
use crate::plugin::PluginManager;
use kxed_core::{ConfigLoader, ConfigRepository};
use std::panic::Location;

/// `provide_with` 的一条登记：预检与 `start` 各按已加载的配置执行一次。
pub(crate) type ConfiguredState =
    Box<dyn Fn(&ConfigRepository) -> crate::Result<StateProvider> + Send>;

impl App {
    /// 配置来源，缺省为 `ConfigLoader::new()`：工作目录的 `config/**/*.toml`（文件路径即 namespace）、
    /// `config/environments/<KXED_ENV>/`、`.env` 与 `KXED__*` 环境变量。
    /// 只设置来源，读取 section 用上下文或 `provide_with` 闭包参数上的 `config::<T>()`；换配置根或在测试里覆盖键时传自己的 loader，重复调用时 `start` 失败。
    pub fn config(mut self, loader: ConfigLoader) -> Self {
        let slot = &mut self.config_loader;
        set_once(slot, loader, "config", &mut self.startup_errors);
        self
    }

    /// 注入业务 state：handler 与 plugin 按类型用 `state::<T>()` 读到同一个实例，不必为此写 Plugin。
    /// 同一类型只能提供一次，与 plugin 提供的类型重复时 `start` 失败。
    pub fn provide<T>(mut self, value: T) -> Self
    where
        T: Send + Sync + 'static,
    {
        self.provided
            .push(Box::new(move |plugins: &mut PluginManager| {
                plugins.provide(value).map(drop)
            }));
        self
    }

    /// 与 [`App::provide`] 相同，值由配置构造：`|config| Ok(config.config::<MailConfig>()?.mailer())`。
    /// 闭包同步执行、不做 I/O，`KXED_CONFIG_CHECK` 预检同样执行它并报出同一条错误；要连库的依赖放进 [`App::plugins_with`]。
    #[track_caller]
    pub fn provide_with<T, F>(mut self, build: F) -> Self
    where
        T: Send + Sync + 'static,
        F: Fn(&ConfigRepository) -> crate::Result<T> + Send + 'static,
    {
        let caller = Location::caller();
        self.configured.push(Box::new(move |config| {
            let value = build(config)
                .map_err(|error| format!("App::provide_with at {caller} failed: {error}"))?;
            let provide: StateProvider =
                Box::new(move |plugins: &mut PluginManager| plugins.provide(value).map(drop));
            Ok(provide)
        }));
        self
    }

    pub(super) fn loader(&self) -> ConfigLoader {
        self.config_loader.clone().unwrap_or_default()
    }

    /// 预检只要错误，构造出的值随即丢弃。
    pub(super) fn configured_errors(&self, config: &ConfigRepository) -> Vec<String> {
        self.configured
            .iter()
            .filter_map(|build| build(config).err())
            .map(|error| error.to_string())
            .collect()
    }

    /// 并入 `provide` 的队列，由 assembly 在任何 plugin 注册之前按同一顺序注入。
    pub(super) fn build_configured(&mut self, config: &ConfigRepository) -> crate::Result<()> {
        for build in std::mem::take(&mut self.configured) {
            let provide = build(config)?;
            self.provided.push(provide);
        }
        Ok(())
    }
}
