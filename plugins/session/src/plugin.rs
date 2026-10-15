use crate::cookie_keys::{self, CookieKeys};
use crate::layer::{build_transform, InstalledStore};
use crate::SessionBackend;
use crate::{SessionConfig, SessionStoreLocality, SessionStoreScope};
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalUse, ProcessTopology};

type StoreInstaller =
    Box<dyn FnOnce(&SessionConfig, Option<CookieKeys>) -> PluginResult<InstalledStore> + Send>;

/// 预检与 start 同一个判定：signed 或 private 模式既没写 key 又没配 `app.key` 时两处给出同一条报错。
fn resolve_keys(session: &SessionConfig, app: &AppConfig) -> PluginResult<Option<CookieKeys>> {
    cookie_keys::resolve(session, app).map_err(PluginError::config)
}

enum StoreSource {
    /// `session.backend` 选出的 store 要等 `RedisPlugin` 或 `SeaOrmPlugin` start 后才能建出。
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
    /// 按 `session.backend` 选择 store：`memory`（缺省）在进程内，`redis` 用 `RedisPlugin` 的连接池，
    /// `database` 存进 `SeaOrmPlugin` 连接的库；选中的后端缺依赖时预检与启动同样失败。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Configured,
            scope: None,
        }
    }

    /// 应用自己实现的 `SessionBackend`，作用域由调用方决定，框架不做集群判定。
    pub fn backend(backend: impl SessionBackend) -> Self {
        Self::provided(
            Box::new(move |config, keys| {
                build_transform(backend, config, keys, Default::default())
            }),
            SessionStoreLocality::CallerDefined,
        )
    }

    /// 只给内嵌 session 的组合 plugin（如 `FlyAccountPlugin::seaorm`）用：固定存进 `SeaOrmPlugin` 连接的库，
    /// `session.backend` 只能不写或写 `database`。应用写 `new()` 加 `session.backend = "database"`。
    #[doc(hidden)]
    #[cfg(feature = "storage-sql")]
    pub fn embedded_database() -> Self {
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
        #[cfg(feature = "storage-redis")]
        if matches!(self.source, StoreSource::Configured) {
            dependencies.after::<kxed_plugin_redis::RedisPlugin>();
        }
        // 缺 SeaOrmPlugin 由 check_config 报出带 feature 名的错误，图解析只给出通用的 capability 缺失。
        #[cfg(feature = "storage-sql")]
        if matches!(self.source, StoreSource::Configured | StoreSource::Database) {
            dependencies.after::<kxed_plugin_seaorm::SeaOrmPlugin>();
        }
    }

    /// 构造时已知作用域的 store 在 build 就定下 scope；集群下是否允许已由框架在 build 之前判定。
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let probe = ctx.process_local_probe()?;
        let Some(locality) = self.known_locality(&probe)? else {
            return Ok(());
        };
        let topology = ctx.require_state::<ProcessTopology>()?;
        self.scope = Some(SessionStoreScope::evaluate(&topology, locality));
        Ok(())
    }

    /// `plugins_with` 里的 `SessionPlugin` 预检时没有实例，缺 `RedisPlugin` 或 `SeaOrmPlugin`、内存后端超出预算仍要与 start 同样拦下。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SessionConfig>()?;
        resolve_keys(&config, &*probe.config::<AppConfig>()?)?;
        if crate::select::choose(probe, config.backend)? == crate::select::Choice::Memory {
            config
                .validate_memory_budget()
                .map_err(|error| PluginError::message(error.to_string()))?;
        }
        Ok(())
    }

    /// 自带 store 的入口不读 `session.backend`，写了别的后端说明配置与代码不一致，按配置错误拒绝。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let session = probe.config::<SessionConfig>()?;
        resolve_keys(&session, &*probe.config::<AppConfig>()?)?;
        match &self.source {
            StoreSource::Configured => Self::check_type_config(probe),
            StoreSource::Provided { .. } if !probe.configured("session.backend")? => Ok(()),
            StoreSource::Provided { .. } => Err(PluginError::message(
                "session.backend only applies to SessionPlugin::new(); SessionPlugin::sql and SessionPlugin::backend bring their own store, so remove session.backend",
            )),
            #[cfg(feature = "storage-sql")]
            StoreSource::Database => crate::select::check_embedded_database(
                probe,
                probe.config::<SessionConfig>()?.backend,
            ),
        }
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
        let keys = resolve_keys(&config, &*ctx.config::<AppConfig>()?)?;
        let (installed, scope) = match &mut self.source {
            StoreSource::Configured => {
                let probe = ctx.process_local_probe()?;
                let choice = crate::select::choose(&probe, config.backend)?;
                let topology = ctx.require_state::<ProcessTopology>()?;
                let scope = SessionStoreScope::evaluate(&topology, choice.locality());
                (
                    crate::select::install(choice, &ctx, config.as_ref(), keys).await?,
                    scope,
                )
            }
            StoreSource::Provided { installer, .. } => {
                let install = installer.take().ok_or_else(|| {
                    PluginError::message("session store installer was already consumed")
                })?;
                (install(config.as_ref(), keys)?, evaluated(&mut self.scope)?)
            }
            #[cfg(feature = "storage-sql")]
            StoreSource::Database => (
                crate::select::install_database(&ctx, config.as_ref(), keys).await?,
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
