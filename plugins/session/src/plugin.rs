use crate::layer::{build_transform, InstalledStore};
use crate::SessionBackend;
use crate::{SessionBackendKind, SessionConfig, SessionStoreLocality, SessionStoreScope};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalUse, ProcessTopology};

type StoreInstaller = Box<dyn FnOnce(&SessionConfig) -> PluginResult<InstalledStore> + Send>;

enum StoreSource {
    /// `session.backend` 在 start 时决定，要等 `RedisPlugin` 提供连接池后才知道 `auto` 落在哪个后端。
    Configured,
    Provided {
        installer: Option<StoreInstaller>,
        locality: SessionStoreLocality,
    },
    /// 连接要等 `SeaOrmPlugin` start 后才有，作用域只看 `database.url`，build 时即可判定。
    #[cfg(feature = "storage-sql")]
    Database,
}

pub struct SessionCapability;

impl PluginCapability for SessionCapability {}

pub struct SessionPlugin {
    source: StoreSource,
    scope: Option<SessionStoreScope>,
}

impl SessionPlugin {
    /// 按 `session.backend` 选择 store：`auto`（默认）在 `RedisPlugin` 提供连接池时用 Redis，否则用进程内 memory；
    /// `database` 存进 `SeaOrmPlugin` 连接的库。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Configured,
            scope: None,
        }
    }

    /// 应用自己实现的 `SessionBackend`，作用域由调用方决定，框架不做集群判定。
    pub fn backend(backend: impl SessionBackend) -> Self {
        Self::provided(
            Box::new(move |config| build_transform(backend, config, Default::default())),
            SessionStoreLocality::CallerDefined,
        )
    }

    /// 记录存进 `SeaOrmPlugin` 连接的库，start 时建表；多个进程连同一个库即共享 session，SQLite 内存库按进程内 store 判定。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn database() -> Self {
        Self {
            source: StoreSource::Database,
            scope: None,
        }
    }

    /// 记录存进应用自己建好的 SQL store，全集群可读；内存 SQLite 只在本进程内，按进程内 store 判定。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn sql(store: crate::SqlSessionStore) -> Self {
        let locality = if store.is_process_local() {
            SessionStoreLocality::ProcessLocal
        } else {
            SessionStoreLocality::Shared
        };
        Self::provided(
            Box::new(move |config| build_transform(store, config, Default::default())),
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

    /// 构造时或凭配置就能确定作用域的 store；`session.backend` 选出的 store 返回 `None`。
    fn known_locality(
        &self,
        #[cfg_attr(not(feature = "storage-sql"), expect(unused_variables))]
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Option<SessionStoreLocality>> {
        match &self.source {
            StoreSource::Configured => Ok(None),
            StoreSource::Provided { locality, .. } => Ok(Some(*locality)),
            #[cfg(feature = "storage-sql")]
            StoreSource::Database => crate::select::database_locality(probe).map(Some),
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
        #[cfg(feature = "redis")]
        if matches!(self.source, StoreSource::Configured) {
            dependencies.after::<kxed_plugin_redis::RedisPlugin>();
        }
        // 缺 SeaOrmPlugin 由 check_config 报出带 feature 名的错误，图解析只给出通用的 capability 缺失。
        #[cfg(feature = "storage-sql")]
        if matches!(self.source, StoreSource::Configured | StoreSource::Database) {
            dependencies.after::<kxed_plugin_seaorm::SeaOrmPlugin>();
        }
    }

    /// 构造时已知作用域的 store 在 build 就判定集群下是否允许，不等到 start。
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let probe = ctx.process_local_probe()?;
        self.check_config(&probe)?;
        let Some(locality) = self.known_locality(&probe)? else {
            return Ok(());
        };
        let topology = ctx.require_state::<ProcessTopology>()?;
        topology.check_process_local(&self.process_local_surfaces(&probe)?)?;
        self.scope = Some(SessionStoreScope::evaluate(&topology, locality));
        Ok(())
    }

    /// `plugins_with` 里的 `SessionPlugin` 预检时没有实例，缺 `RedisPlugin` 或 `SeaOrmPlugin` 仍要与 start 同样拦下。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let backend = probe.config::<SessionConfig>()?.backend;
        if matches!(
            backend,
            SessionBackendKind::Redis | SessionBackendKind::Database
        ) {
            crate::select::choose(probe, backend)?;
        }
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        let config = probe.config::<SessionConfig>()?;
        let memory = match &self.source {
            StoreSource::Configured => {
                crate::select::choose(probe, config.backend)? == crate::select::Choice::Memory
            }
            #[cfg(feature = "storage-sql")]
            StoreSource::Database if !probe.registered::<kxed_plugin_seaorm::SeaOrmPlugin>() => {
                return Err(PluginError::message(
                    "SessionPlugin::database requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `session-sqlite`, `session-postgres` and `session-mysql` alone do not export kxed::plugins::seaorm",
                ));
            }
            #[cfg(feature = "storage-sql")]
            StoreSource::Database
                if matches!(
                    config.backend,
                    SessionBackendKind::Auto | SessionBackendKind::Database
                ) =>
            {
                false
            }
            _ if config.backend != SessionBackendKind::Auto => {
                return Err(PluginError::message(
                    "session.backend only applies to SessionPlugin::new(); SessionPlugin::database stores sessions in the SeaOrmPlugin database and accepts \"auto\" or \"database\", SessionPlugin::sql and SessionPlugin::backend bring their own store and need \"auto\"",
                ));
            }
            _ => false,
        };
        if memory {
            config
                .validate_memory_budget()
                .map_err(|error| PluginError::message(error.to_string()))?;
        }
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let locality = match self.known_locality(probe)? {
            Some(locality) => locality,
            None => {
                crate::select::choose(probe, probe.config::<SessionConfig>()?.backend)?.locality()
            }
        };
        Ok(crate::topology::process_local_use(locality))
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SessionConfig>()?;
        let (installed, scope) = match &mut self.source {
            StoreSource::Configured => {
                let probe = ctx.process_local_probe()?;
                let choice = crate::select::choose(&probe, config.backend)?;
                let topology = ctx.require_state::<ProcessTopology>()?;
                topology
                    .check_process_local(&crate::topology::process_local_use(choice.locality()))?;
                let scope = SessionStoreScope::evaluate(&topology, choice.locality());
                (
                    crate::select::install(choice, &ctx, config.as_ref()).await?,
                    scope,
                )
            }
            StoreSource::Provided { installer, .. } => {
                let install = installer.take().ok_or_else(|| {
                    PluginError::message("session store installer was already consumed")
                })?;
                (install(config.as_ref())?, evaluated(&mut self.scope)?)
            }
            #[cfg(feature = "storage-sql")]
            StoreSource::Database => (
                crate::select::install_database(&ctx, config.as_ref()).await?,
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
