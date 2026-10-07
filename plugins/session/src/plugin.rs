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
}

pub struct SessionCapability;

impl PluginCapability for SessionCapability {}

pub struct SessionPlugin {
    source: StoreSource,
    scope: Option<SessionStoreScope>,
}

impl SessionPlugin {
    /// 按 `session.backend` 选择 store：`auto`（默认）在 `RedisPlugin` 提供连接池时用 Redis，否则用进程内 memory。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Configured,
            scope: None,
        }
    }

    pub fn with_backend(backend: impl SessionBackend) -> Self {
        Self::provided(
            Box::new(move |config| build_transform(backend, config, Default::default())),
            SessionStoreLocality::CallerDefined,
        )
    }

    /// 记录存进应用的 SQL 数据库，全集群可读；内存 SQLite 只在本进程内，按进程内 store 判定。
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
    }

    /// 构造时已知作用域的 store 在 build 就判定集群下是否允许，不等到 start。
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let probe = ctx.process_local_probe()?;
        self.check_config(&probe)?;
        let StoreSource::Provided { locality, .. } = &self.source else {
            return Ok(());
        };
        let locality = *locality;
        let topology = ctx.require_state::<ProcessTopology>()?;
        topology.check_process_local(&self.process_local_surfaces(&probe)?)?;
        self.scope = Some(SessionStoreScope::evaluate(&topology, locality));
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SessionConfig>()?;
        let memory = match &self.source {
            StoreSource::Provided { .. } if config.backend != SessionBackendKind::Auto => {
                return Err(PluginError::message(
                    "session.backend only applies to SessionPlugin::new(); SessionPlugin::with_backend and SessionPlugin::sql bring their own store, so leave session.backend = \"auto\"",
                ));
            }
            StoreSource::Provided { .. } => false,
            StoreSource::Configured => {
                crate::select::choose(probe, config.backend)? == crate::select::Choice::Memory
            }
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
        let locality = match &self.source {
            StoreSource::Provided { locality, .. } => *locality,
            StoreSource::Configured => {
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
                    crate::select::install(choice, &ctx, config.as_ref())?,
                    scope,
                )
            }
            StoreSource::Provided { installer, .. } => {
                let install = installer.take().ok_or_else(|| {
                    PluginError::message("session store installer was already consumed")
                })?;
                let scope = self.scope.take().ok_or_else(|| {
                    PluginError::message("session store scope was not evaluated in build")
                })?;
                (install(config.as_ref())?, scope)
            }
        };
        ctx.provide(installed.handle)?;
        ctx.provide(installed.metrics)?;
        ctx.provide(scope)?;
        ctx.http_transform(HttpStage::Session, installed.transform)
    }
}
