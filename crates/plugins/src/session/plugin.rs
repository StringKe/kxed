use crate::session::cookie_keys::{self, CookieKeys};
use crate::session::layer::{build_transform, InstalledStore};
use crate::session::store::select;
use crate::session::SessionBackend;
use crate::session::{SessionConfig, SessionStoreLocality, SessionStoreScope};
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalUse, ProcessTopology};

type StoreInstaller =
    Box<dyn FnOnce(&SessionConfig, Option<CookieKeys>) -> PluginResult<InstalledStore> + Send>;

fn resolve_keys(session: &SessionConfig, app: &AppConfig) -> PluginResult<Option<CookieKeys>> {
    cookie_keys::resolve(session, app).map_err(PluginError::config)
}

enum StoreSource {
    Configured,
    Provided {
        installer: Option<StoreInstaller>,
        locality: SessionStoreLocality,
    },
    #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
    Database,
}

/// [`SessionPlugin`] 注册后向插件依赖图提供的会话能力标记。
pub struct SessionCapability;

impl PluginCapability for SessionCapability {}

/// HTTP Cookie 会话插件，负责挂载 `HttpStage::Session` 中间件并发布 [`crate::session::SessionReader`]、[`crate::session::SessionMetrics`] 与 [`SessionStoreScope`]。
pub struct SessionPlugin {
    source: StoreSource,
    scope: Option<SessionStoreScope>,
}

impl SessionPlugin {
    /// 按 `session.backend` 配置选择存储后端：`memory`（默认）驻留当前进程，`redis` 复用 `RedisPlugin` 连接池，`database` 写入 `SeaOrmPlugin` 数据库。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Configured,
            scope: None,
        }
    }

    /// 使用调用方提供的自定义 [`SessionBackend`]，其多进程共享语义由调用方自行保证，插件不做集群降级判定。
    pub fn backend(backend: impl SessionBackend) -> Self {
        Self::provided(
            Box::new(move |config, keys| {
                build_transform(backend, config, keys, Default::default())
            }),
            SessionStoreLocality::CallerDefined,
        )
    }

    #[doc(hidden)]
    #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
    pub fn embedded_database() -> Self {
        Self {
            source: StoreSource::Database,
            scope: None,
        }
    }

    /// 使用调用方已初始化的 [`crate::session::SqlSessionStore`]；文件与网络数据库按集群共享判定，内存 SQLite 按进程内存储判定。
    #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm"))))
    )]
    pub fn sql(store: crate::session::SqlSessionStore) -> Self {
        let locality = if store.is_process_local() {
            SessionStoreLocality::ProcessLocal
        } else {
            SessionStoreLocality::Shared
        };
        Self::provided(
            Box::new(move |config, keys| build_transform(store, config, keys, Default::default())),
            locality,
        )
    }

    fn provided(installer: StoreInstaller, locality: SessionStoreLocality) -> Self {
        Self {
            source: StoreSource::Provided {
                installer: Some(installer),
                locality,
            },
            scope: None,
        }
    }

    fn known_locality(
        &self,
        #[cfg_attr(
            not(any(feature = "session-sql", all(feature = "session", feature = "seaorm"))),
            expect(unused_variables)
        )]
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Option<SessionStoreLocality>> {
        match &self.source {
            StoreSource::Configured => Ok(None),
            StoreSource::Provided { locality, .. } => Ok(Some(*locality)),
            #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
            StoreSource::Database => select::database_locality(probe).map(Some),
        }
    }
}

impl Default for SessionPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for SessionPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<SessionCapability>();
        #[cfg(feature = "session-redis")]
        if matches!(self.source, StoreSource::Configured) {
            dependencies.after::<crate::redis::RedisPlugin>();
        }
        // 使用 after 而非硬依赖，以便缺少 SeaOrmPlugin 时由 check_config 给出指名 feature 的配置诊断。
        #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
        if matches!(self.source, StoreSource::Configured | StoreSource::Database) {
            dependencies.after::<crate::seaorm::SeaOrmPlugin>();
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let probe = ctx.process_local_probe()?;
        let Some(locality) = self.known_locality(&probe)? else {
            return Ok(());
        };
        let topology = ctx.require_state::<ProcessTopology>()?;
        self.scope = Some(SessionStoreScope::evaluate(&topology, locality));
        Ok(())
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SessionConfig>()?;
        resolve_keys(&config, &*probe.config::<AppConfig>()?)?;
        if select::choose(probe, config.backend)? == select::Choice::Memory {
            config
                .validate_memory_budget()
                .map_err(|error| PluginError::message(error.to_string()))?;
        }
        Ok(())
    }

    /// 显式注入存储实例的构造方式不读取 `session.backend`；若同时配置该键则按配置冲突拒绝启动。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let session = probe.config::<SessionConfig>()?;
        resolve_keys(&session, &*probe.config::<AppConfig>()?)?;
        match &self.source {
            StoreSource::Configured => Self::check_type_config(probe),
            StoreSource::Provided { .. } if !probe.configured("session.backend")? => Ok(()),
            StoreSource::Provided { .. } => Err(PluginError::message(
                "session.backend only applies to SessionPlugin::new(); SessionPlugin::sql and SessionPlugin::backend bring their own store, so remove session.backend",
            )),
            #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
            StoreSource::Database => {
                select::check_embedded_database(probe, probe.config::<SessionConfig>()?.backend)
            }
        }
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let locality = match self.known_locality(probe)? {
            Some(locality) => locality,
            None => select::choose(probe, probe.config::<SessionConfig>()?.backend)?.locality(),
        };
        Ok(crate::session::topology::process_local_use(locality))
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SessionConfig>()?;
        let keys = resolve_keys(&config, &*ctx.config::<AppConfig>()?)?;
        let (installed, scope) = match &mut self.source {
            StoreSource::Configured => {
                let probe = ctx.process_local_probe()?;
                let choice = select::choose(&probe, config.backend)?;
                let topology = ctx.require_state::<ProcessTopology>()?;
                let scope = SessionStoreScope::evaluate(&topology, choice.locality());
                (
                    select::install(choice, &ctx, config.as_ref(), keys).await?,
                    scope,
                )
            }
            StoreSource::Provided { installer, .. } => {
                let install = installer.take().ok_or_else(|| {
                    PluginError::message("session store installer was already consumed")
                })?;
                (install(config.as_ref(), keys)?, evaluated(&mut self.scope)?)
            }
            #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
            StoreSource::Database => (
                select::install_database(&ctx, config.as_ref(), keys).await?,
                evaluated(&mut self.scope)?,
            ),
        };
        ctx.provide(installed.handle)?;
        ctx.provide(installed.metrics)?;
        ctx.provide(scope)?;
        ctx.http_transform(HttpStage::Session, installed.transform)
    }
}

fn evaluated(scope: &mut Option<SessionStoreScope>) -> PluginResult<SessionStoreScope> {
    scope
        .take()
        .ok_or_else(|| PluginError::message("session store scope was not evaluated in build"))
}
