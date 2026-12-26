use super::{
    AppState, Plugin, PluginCapability, PluginCapabilityId, PluginError, PluginId, PluginResult,
};
use crate::database::AppStorageDefaults;
use crate::{ConfigLoader, ConfigRepository, ConfigSection, HttpBodyLimit, HttpHandlerTimeout};
use std::any::Any;
use std::sync::Arc;

/// [`Plugin::process_local_surfaces`] 的输入：配置、本 App 注册了哪些 plugin、已提供的 capability，以及它们在 `declare` 里 [`publish`](super::PluginDeclaration::publish) 的值。
/// 选 `redis` 或 `database` 后端的配置是否成立取决于 `RedisPlugin`、`SeaOrmPlugin` 是否注册，只看配置判断不了。
#[derive(Clone)]
pub struct ProcessLocalProbe {
    config: ConfigRepository,
    plugins: Arc<[PluginId]>,
    capabilities: Arc<[PluginCapabilityId]>,
    published: Published,
    http_body_limit: Option<HttpBodyLimit>,
    http_handler_timeout: Option<HttpHandlerTimeout>,
    storage_defaults: AppStorageDefaults,
    command_process: bool,
}

/// 各注册实例在 `declare` 里发布的值，按注册顺序排列。
#[derive(Clone, Default)]
pub struct Published(pub(crate) Arc<[Arc<dyn Any + Send + Sync>]>);

/// manager 在 build 前写入的注册清单，start 阶段的 probe 据此与预检看到同一组 plugin、capability 与发布值。
pub(crate) struct RegisteredPlugins(
    pub(crate) Arc<[PluginId]>,
    pub(crate) Arc<[PluginCapabilityId]>,
    pub(crate) Published,
);

impl ProcessLocalProbe {
    pub fn new(config: ConfigRepository, plugins: Vec<PluginId>) -> Self {
        Self {
            config,
            plugins: plugins.into(),
            capabilities: Arc::from([]),
            published: Published::default(),
            http_body_limit: None,
            http_handler_timeout: None,
            storage_defaults: AppStorageDefaults::default(),
            command_process: false,
        }
    }

    /// 装入 [`PluginRegistry::provided_capabilities`](super::PluginRegistry::provided_capabilities)，让预检与 start 看到同一组已提供的能力。
    #[must_use]
    pub fn with_capabilities(mut self, capabilities: Vec<PluginCapabilityId>) -> Self {
        self.capabilities = capabilities.into();
        self
    }

    /// host 在预检里按 start 注入的同一个值设置，plugin 才能在预检与 start 里做同一个 body 上限判定。
    #[must_use]
    pub fn with_http_body_limit(mut self, limit: HttpBodyLimit) -> Self {
        self.http_body_limit = Some(limit);
        self
    }

    /// host 在预检里按 start 注入的同一个值设置，plugin 才能在预检与 start 里做同一个 handler 时限判定。
    #[must_use]
    pub fn with_http_handler_timeout(mut self, timeout: HttpHandlerTimeout) -> Self {
        self.http_handler_timeout = Some(timeout);
        self
    }

    /// 自建 host 在预检里装入 [`PluginRegistry::published`](super::PluginRegistry::published)，与 start 看到同一组发布值；
    /// 漏装时 `published` 在预检里为空，依赖它的判定只在启动时报出。
    #[must_use]
    pub fn with_published(mut self, published: Published) -> Self {
        self.published = published;
        self
    }

    /// 装入全局 [`AppStorageDefaults`]，让预检与启动解析同一套表名前缀默认值。
    #[must_use]
    pub fn with_storage_defaults(mut self, defaults: AppStorageDefaults) -> Self {
        self.storage_defaults = defaults;
        self
    }

    /// 没注入 `ConfigRepository` 的自建 host 按只有缺省值的空仓库判定，`check_config` 拒绝缺省值时 build 照样失败。
    pub(crate) fn from_state(state: &AppState) -> PluginResult<Self> {
        let config = match state.get::<ConfigRepository>() {
            Some(config) => config.as_ref().clone(),
            None => defaults_only()?,
        };
        let registered = state.get::<RegisteredPlugins>();
        let plugins = registered
            .as_ref()
            .map_or_else(|| Arc::from([]), |registered| registered.0.clone());
        let capabilities = registered
            .as_ref()
            .map_or_else(|| Arc::from([]), |registered| registered.1.clone());
        let published = registered
            .map(|registered| registered.2.clone())
            .unwrap_or_default();
        let http_body_limit = state.get::<HttpBodyLimit>().map(|limit| *limit);
        let http_handler_timeout = state.get::<HttpHandlerTimeout>().map(|timeout| *timeout);
        let storage_defaults = AppStorageDefaults::from_state(state);
        let command_process = crate::command::CommandProcess::is_active(state);
        Ok(Self {
            config,
            plugins,
            capabilities,
            published,
            http_body_limit,
            http_handler_timeout,
            storage_defaults,
            command_process,
        })
    }

    /// 本次运行是否为一次性命令进程（`migrate up` 等 `CommandProcess`）；`config check` 校验服务配置，固定返回 `false`。
    pub fn is_command_process(&self) -> bool {
        self.command_process
    }

    /// 应用级全局存储表前缀默认值（未注入时为空默认值）。
    pub fn storage_defaults(&self) -> &AppStorageDefaults {
        &self.storage_defaults
    }

    /// 其他 plugin 在 `declare` 里发布的 `T`，按注册顺序；预检与 start 读到同一组，没有实例发布时为空。
    pub fn published<T: Any>(&self) -> impl Iterator<Item = &T> {
        self.published
            .0
            .iter()
            .filter_map(|value| value.downcast_ref::<T>())
    }

    /// 核心 HTTP 准入层的请求体上限；`None` 表示 host 没有注入，本进程没有已知的核心上限。
    pub fn http_body_limit(&self) -> Option<HttpBodyLimit> {
        self.http_body_limit
    }

    /// 核心 HTTP 准入层的单次 handler 时限；`None` 表示 host 没有注入，本进程没有已知的 handler 时限。
    pub fn http_handler_timeout(&self) -> Option<HttpHandlerTimeout> {
        self.http_handler_timeout
    }

    pub fn config<T>(&self) -> PluginResult<Arc<T>>
    where
        T: ConfigSection,
    {
        self.config.config::<T>().map_err(PluginError::from)
    }

    /// 当前进程选定的配置环境（`KXED_ENV`），例如 `local`、`test`、`production`。
    pub fn environment(&self) -> &str {
        self.config.environment()
    }

    pub fn is_registered<P: Plugin>(&self) -> bool {
        self.plugins.contains(&PluginId::of::<P>())
    }

    /// 是否有已注册插件通过 `provide_capability::<C>()` 声明了该能力；兼容独立插件与组合入口。
    pub fn has_capability<C: PluginCapability>(&self) -> bool {
        self.capabilities.contains(&PluginCapabilityId::of::<C>())
    }

    /// 按能力标识判断是否已有插件提供该能力。
    pub fn has_capability_id(&self, id: PluginCapabilityId) -> bool {
        self.capabilities.contains(&id)
    }

    /// 配置来源里显式写了 `path`；section 缺省值不算，plugin 据此区分「没写」与「写了缺省值」。
    pub fn configured(&self, path: &str) -> PluginResult<bool> {
        self.config.contains(path).map_err(PluginError::from)
    }
}

/// 不读文件、dotenv 与进程环境，只有各 section 的缺省值。
fn defaults_only() -> PluginResult<ConfigRepository> {
    ConfigLoader::new()
        .read_files(false)
        .read_dotenv(false)
        .read_process_environment(false)
        .load()
        .map_err(PluginError::from)
}
