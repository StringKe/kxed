use super::App;
use super::builder::{StateProvider, set_once};
use crate::plugin::{PluginError, PluginManager};
use kxed_core::crypto::{Webhook, WebhookSource, WebhookSources, WebhooksConfig};
use kxed_core::{ConfigError, ConfigLoader, ConfigRepository, ConfigSection};
use serde_json::Value;
use std::any::{TypeId, type_name};
use std::panic::Location;

/// App builder 单值 setter 覆盖的一条配置项（键路径、setter 名称与覆盖值）。
#[derive(Clone, Debug)]
pub(crate) struct BuilderOverride {
    pub(crate) key: &'static str,
    pub(crate) setter: &'static str,
    pub(crate) value: Value,
}

/// 统一纯解析结果：保留原始配置供排查来源，同时提供合并了 App builder 覆盖后的最终生效配置。
pub(crate) struct ResolvedAppConfig {
    pub(crate) raw: ConfigRepository,
    pub(crate) effective: ConfigRepository,
    pub(crate) overrides: Vec<BuilderOverride>,
}

/// `provide_with` 的一条登记：预检与 `start` 各按已加载的配置执行一次。
pub(crate) type ConfiguredState =
    Box<dyn Fn(&ConfigRepository) -> crate::Result<StateProvider> + Send>;

/// 一条业务 state 登记的类型，预检据此判定 `start` 才会报出的类型重复。
pub(crate) type ProvidedType = (TypeId, &'static str);

/// `PluginError::DuplicateState` 里的 owner：`start` 先以 `kxed` 注入这些框架 state，再以 `assembly` 注入 `provide` 的值。
const FRAMEWORK_OWNER: &str = "kxed";
const APP_OWNER: &str = "assembly";

impl App {
    /// 配置来源，缺省为 `ConfigLoader::new()`：工作目录的 `config/**/*.toml`（文件路径即 namespace）、`config/environments/<KXED_ENV>/`、`.env` 与 `KXED__*` 环境变量。
    /// 只设置来源，读取 section 用上下文或 `provide_with` 闭包参数上的 `config::<T>()`；换配置根或在测试里覆盖键时传自己的 loader，重复调用时 `start` 失败。
    pub fn config(mut self, loader: ConfigLoader) -> Self {
        let slot = &mut self.config_loader;
        set_once(slot, loader, "config", &mut self.startup_errors);
        self
    }

    /// 注入业务 state：handler 用 `state::<T>()` 或 `require_state::<T>()`、plugin 上下文用 `require_state::<T>()` 读到同一个实例，不必为此写 Plugin。
    /// 同一类型只能提供一次，重复时 `start` 失败：与框架 state 或本 App 其他登记重复时预检报出同一条错误，与 plugin 提供的类型重复只在 `start` 判定。
    pub fn provide<T>(mut self, value: T) -> Self
    where
        T: Send + Sync + 'static,
    {
        self.provided_types.push(provided_type::<T>());
        self.provided
            .push(Box::new(move |plugins: &mut PluginManager| {
                plugins.provide(value).map(drop)
            }));
        self
    }

    /// 与 [`App::provide`] 相同，值由配置构造：`|config| Ok(config.config::<MailConfig>()?.mailer())`。
    /// 闭包同步执行、不做 I/O，`config check` 预检同样执行它并报出同一条错误；要连库的依赖放进 [`App::plugins_with`]。
    #[track_caller]
    pub fn provide_with<T, F>(mut self, build: F) -> Self
    where
        T: Send + Sync + 'static,
        F: Fn(&ConfigRepository) -> crate::Result<T> + Send + 'static,
    {
        let caller = Location::caller();
        self.provided_types.push(provided_type::<T>());
        self.configured.push(Box::new(move |config| {
            let value = build(config)
                .map_err(|error| format!("App::provide_with at {caller} failed: {error}"))?;
            let provide: StateProvider =
                Box::new(move |plugins: &mut PluginManager| plugins.provide(value).map(drop));
            Ok(provide)
        }));
        self
    }

    /// 应用自己的配置判定，例如拒绝 local 环境的演示密钥绑到回环之外：预检与 `start` 各执行一次，失败时两边报同一条带调用位置的错误，`start` 不启动任何 plugin。闭包同步执行、不做 I/O。
    #[track_caller]
    pub fn config_rule<F>(mut self, rule: F) -> Self
    where
        F: Fn(&ConfigRepository) -> crate::Result<()> + Send + 'static,
    {
        let caller = Location::caller();
        self.configured.push(Box::new(move |config| {
            rule(config)
                .map_err(|error| format!("App::config_rule at {caller} failed: {error}"))?;
            let nothing: StateProvider = Box::new(|_: &mut PluginManager| Ok(()));
            Ok(nothing)
        }));
        self
    }

    /// 声明应用直接消费某个由 plugin 定义的配置段（例如在 [`App::plugins_with`] 闭包里读取 `DatabaseConfig` 自建连接而不注册 `SeaOrmPlugin`）。
    /// 预检与 `start` 均对 `S` 执行一次反序列化校验，并将该配置段标记为已认领。
    #[track_caller]
    pub fn uses_config<S: ConfigSection>(mut self) -> Self {
        let caller = Location::caller();
        self.configured.push(Box::new(move |config| {
            config
                .config::<S>()
                .map_err(|error| format!("App::uses_config at {caller} failed: {error}"))?;
            let nothing: StateProvider = Box::new(|_: &mut PluginManager| Ok(()));
            Ok(nothing)
        }));
        self
    }

    /// 登记 webhook 来源 `S`：预检与 `start` 各按 `S::SCHEME` 检查一次 `webhooks.<name>` 的密钥，第三方格式缺 `secret` 或解不开、`kxed` 格式既没有 `secret` 也没有 `app.key` 时两边报同一条错误，不等第一条回调才 500。
    /// 没登记的来源仍可在 handler 里使用，第一次用到时每进程 warn 一次。
    #[track_caller]
    pub fn webhook<S: WebhookSource>(mut self) -> Self {
        let caller = Location::caller();
        self.webhook_sources.push(S::NAME);
        self.configured.push(Box::new(move |config| {
            Webhook::configured::<S>(config).map_err(|error| {
                format!(
                    "App::webhook at {caller} failed: webhooks.{} uses scheme `{}`: {error}",
                    S::NAME,
                    S::SCHEME
                )
            })?;
            let nothing: StateProvider = Box::new(|_: &mut PluginManager| Ok(()));
            Ok(nothing)
        }));
        self
    }

    pub(super) fn loader(&self) -> ConfigLoader {
        let loader = self.config_loader.clone().unwrap_or_default();
        #[cfg(feature = "testing")]
        let loader = loader.apply_test_overrides(|| self.command_readers());
        loader
    }

    /// 收集当前 App 上显式设置的单值 builder 覆盖项，供 `config show`、`check_config` 与 `start` 共用。
    pub(crate) fn builder_overrides(&self) -> Vec<BuilderOverride> {
        let mut overrides = Vec::new();
        if let Some(addr) = self.http_addr {
            overrides.push(BuilderOverride {
                key: "server.http.bind",
                setter: "App::http_bind",
                value: Value::String(addr.to_string()),
            });
        }
        if let Some(addr) = self.ws_addr {
            overrides.push(BuilderOverride {
                key: "server.websocket.bind",
                setter: "App::ws_bind",
                value: Value::String(addr.to_string()),
            });
        }
        if let Some(addr) = self.management_addr {
            overrides.push(BuilderOverride {
                key: "server.management.bind",
                setter: "App::management_bind",
                value: Value::String(addr.to_string()),
            });
        }
        if let Some(concurrency) = self.task_concurrency {
            overrides.push(BuilderOverride {
                key: "tasks.concurrency",
                setter: "App::task_concurrency",
                value: Value::from(concurrency),
            });
        }
        if let Some(timeout) = self.udp_idle_timeout {
            overrides.push(BuilderOverride {
                key: "server.udp.idle_timeout",
                setter: "App::udp_idle_timeout",
                value: Value::String(kxed_duration::format_duration(timeout).to_string()),
            });
        }
        overrides
    }

    /// 统一纯解析：同时产出未叠加 builder 覆盖的原始配置与叠加后的最终生效配置，
    /// 让 `config show`、`config_rule`、`check_config` 与 `start` 读到同一份最终生效值。
    pub(crate) fn resolve_config(&self) -> std::result::Result<ResolvedAppConfig, ConfigError> {
        let base = self.loader();
        let overrides = self.builder_overrides();
        let raw = base.clone().load()?;
        let effective = if overrides.is_empty() {
            raw.clone()
        } else {
            let mut loader = base;
            for item in &overrides {
                loader = loader.with_override(item.key, &item.value)?;
            }
            loader.load()?
        };
        Ok(ResolvedAppConfig {
            raw,
            effective,
            overrides,
        })
    }

    /// 已登记来源之外的 `webhooks.<name>` 多半是来源名拼错；没登记的来源也能在请求时使用，所以只告警。
    pub(super) fn warn_unregistered_webhooks(&self, config: &ConfigRepository) {
        let Ok(webhooks) = config.config::<WebhooksConfig>() else {
            return;
        };
        for name in webhooks.names() {
            if !self.webhook_sources.contains(&name) {
                tracing::warn!(
                    target: "kxed::config",
                    source = name,
                    "webhooks.{name} is not a source registered with App::webhook; check the name against WebhookSource::NAME, or register the source so config check verifies its secret"
                );
            }
        }
    }

    /// 预检只要错误，构造出的值随即丢弃。
    pub(super) fn configured_errors(&self, config: &ConfigRepository) -> Vec<String> {
        self.configured
            .iter()
            .filter_map(|build| build(config).err())
            .map(|error| error.to_string())
            .collect()
    }

    /// 与 `start` 注入时的 `DuplicateState` 同文；plugin 在 start 里提供的 state 预检拿不到，留给 `start` 判定。
    pub(super) fn duplicate_states(&self) -> Vec<String> {
        let mut seen: Vec<(TypeId, &'static str)> = framework_states()
            .into_iter()
            .map(|(id, _)| (id, FRAMEWORK_OWNER))
            .collect();
        let mut errors = Vec::new();
        for &(id, state) in &self.provided_types {
            match seen.iter().find(|(seen, _)| *seen == id) {
                Some(&(_, first)) => errors.push(
                    PluginError::DuplicateState {
                        state,
                        first,
                        second: APP_OWNER,
                    }
                    .to_string(),
                ),
                None => seen.push((id, APP_OWNER)),
            }
        }
        errors
    }

    /// 并入 `provide` 的队列，由 assembly 在任何 plugin 注册之前按同一顺序注入。
    /// 这些闭包只读配置，是预检判 78 的同一组判定：失败标成配置类，`serve` 与启动档命令同样以 78 退出。
    pub(super) fn build_configured(&mut self, config: &ConfigRepository) -> crate::Result<()> {
        for build in std::mem::take(&mut self.configured) {
            let provide = build(config).map_err(PluginError::config)?;
            self.provided.push(provide);
        }
        Ok(())
    }
}

fn provided_type<T: 'static>() -> ProvidedType {
    (TypeId::of::<T>(), type_name::<T>())
}

/// 与 `start` 里 `provide_framework_state`（含 kernel 注入）注入的、应用能写出类型的 state 保持一致。
fn framework_states() -> [ProvidedType; 16] {
    [
        provided_type::<ConfigRepository>(),
        provided_type::<kxed_core::ProcessRole>(),
        provided_type::<kxed_core::ProcessCapabilities>(),
        provided_type::<kxed_core::crypto::AppKey>(),
        provided_type::<kxed_core::crypto::AppKeyRing>(),
        provided_type::<kxed_core::WsRoutes>(),
        provided_type::<kxed_core::command::StatSections>(),
        provided_type::<kxed_core::ManagementRoutes>(),
        provided_type::<kxed_core::ExtraHttpListeners>(),
        provided_type::<kxed_core::HttpDrainSignal>(),
        provided_type::<kxed_core::plugin::BackgroundDrain>(),
        provided_type::<WebhookSources>(),
        provided_type::<kxed_core::HttpBodyLimit>(),
        provided_type::<kxed_core::HttpHandlerTimeout>(),
        provided_type::<kxed_core::ProcessTopology>(),
        provided_type::<kxed_runtime::fabric::FabricHandle>(),
    ]
}
