use super::{AppState, Plugin, PluginError, PluginId, PluginResult};
use crate::{ConfigLoader, ConfigRepository, ConfigSection, HttpBodyLimit};
use std::sync::Arc;

/// [`Plugin::process_local_surfaces`] 的输入：配置与本 App 注册了哪些 plugin。
/// 选 `redis` 或 `database` 后端的配置是否成立取决于 `RedisPlugin`、`SeaOrmPlugin` 是否注册，只看配置判断不了。
#[derive(Clone)]
pub struct ProcessLocalProbe {
    config: ConfigRepository,
    plugins: Arc<[PluginId]>,
    http_body_limit: Option<HttpBodyLimit>,
}

/// manager 在 build 前写入的注册清单，start 阶段的 probe 据此与预检看到同一组 plugin。
pub(crate) struct RegisteredPlugins(pub(crate) Arc<[PluginId]>);

impl ProcessLocalProbe {
    pub fn new(config: ConfigRepository, plugins: Vec<PluginId>) -> Self {
        Self {
            config,
            plugins: plugins.into(),
            http_body_limit: None,
        }
    }

    /// host 在预检里按 start 注入的同一个值设置，plugin 才能在预检与 start 里做同一个 body 上限判定。
    #[must_use]
    pub fn with_http_body_limit(mut self, limit: HttpBodyLimit) -> Self {
        self.http_body_limit = Some(limit);
        self
    }

    /// 没注入 `ConfigRepository` 的自建 host 按只有缺省值的空仓库判定，`check_config` 拒绝缺省值时 build 照样失败。
    pub(crate) fn from_state(state: &AppState) -> PluginResult<Self> {
        let config = match state.get::<ConfigRepository>() {
            Some(config) => config.as_ref().clone(),
            None => defaults_only()?,
        };
        let plugins = state
            .get::<RegisteredPlugins>()
            .map_or_else(|| Arc::from([]), |registered| registered.0.clone());
        let http_body_limit = state.get::<HttpBodyLimit>().map(|limit| *limit);
        Ok(Self {
            config,
            plugins,
            http_body_limit,
        })
    }

    /// 核心 HTTP 准入层的请求体上限；`None` 表示 host 没有注入，本进程没有已知的核心上限。
    pub fn http_body_limit(&self) -> Option<HttpBodyLimit> {
        self.http_body_limit
    }

    pub fn config<T>(&self) -> PluginResult<Arc<T>>
    where
        T: ConfigSection,
    {
        self.config.config::<T>().map_err(PluginError::from)
    }

    pub fn is_registered<P: Plugin>(&self) -> bool {
        self.plugins.contains(&PluginId::of::<P>())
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
