use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::{self, CookieKeys, CookieSessionKeys};
use crate::session::layer::{build_transform, InstalledStore};
use crate::session::store::select;
use crate::session::{
    SessionBackend, SessionBackendKind, SessionConfig, SessionStoreLocality, SessionStoreScope,
};
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalUse, ProcessTopology};

type StoreInstaller = Box<
    dyn FnOnce(&SessionConfig, CookieSpec, Option<CookieKeys>) -> PluginResult<InstalledStore>
        + Send,
>;

fn resolve_keys(session: &SessionConfig, app: &AppConfig) -> PluginResult<Option<CookieKeys>> {
    cookie_keys::resolve(session, app).map_err(PluginError::config)
}

fn resolve_effective_cookie(
    probe: &ProcessLocalProbe,
    session: &SessionConfig,
    app: &AppConfig,
) -> PluginResult<CookieSpec> {
    let explicit_name = probe.configured("session.cookie.name")?;
    let spec = session.cookie.effective_spec(explicit_name, app);
    spec.validate().map_err(PluginError::config)?;
    Ok(spec)
}

fn resolve_cookie_backend(
    probe: &ProcessLocalProbe,
    session: &SessionConfig,
    app: &AppConfig,
) -> PluginResult<(usize, CookieSessionKeys)> {
    let explicit_max = probe.configured("session.max_record_bytes")?;
    let max_bytes = session
        .effective_max_record_bytes(explicit_max)
        .map_err(PluginError::config)?;
    let explicit_mode = probe.configured("session.cookie.protection.mode")?;
    let keys = cookie_keys::resolve_cookie_session(session, explicit_mode, app)
        .map_err(PluginError::config)?;
    Ok((max_bytes, keys))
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
    /// 按 `session.backend` 配置选择存储后端：`memory`（默认）驻留当前进程，`redis` 复用 `RedisPlugin` 连接池，`database` 写入 `SeaOrmPlugin` 数据库，`cookie` 使用 AEAD 加密客户端 Cookie。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Configured,
            scope: None,
        }
    }

    /// 使用调用方提供的自定义 [`SessionBackend`]，其多进程共享语义由调用方自行保证，插件不做集群降级判定。
    pub fn backend(backend: impl SessionBackend) -> Self {
        Self::provided(
            Box::new(move |config, base_cookie, keys| {
                build_transform(backend, config, base_cookie, keys, Default::default())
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
            Box::new(move |config, base_cookie, keys| {
                build_transform(store, config, base_cookie, keys, Default::default())
            }),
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
        let app = probe.config::<AppConfig>()?;
        resolve_effective_cookie(probe, &config, &app)?;
        if config.backend == SessionBackendKind::Cookie {
            resolve_cookie_backend(probe, &config, &app)?;
        } else {
            resolve_keys(&config, &app)?;
        }
        if select::choose(probe, config.backend)? == select::Choice::Memory {
            config
                .validate_memory_budget()
                .map_err(|error| PluginError::message(error.to_string()))?;
        }
        Ok(())
    }

    /// 显式注入存储实例的构造方式不读取 `session.backend`；若同时配置该键则按配置冲突拒绝启动。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        match &self.source {
            StoreSource::Configured => Self::check_type_config(probe),
            StoreSource::Provided { .. } => {
                let session = probe.config::<SessionConfig>()?;
                let app = probe.config::<AppConfig>()?;
                resolve_effective_cookie(probe, &session, &app)?;
                resolve_keys(&session, &app)?;
                if !probe.configured("session.backend")? {
                    Ok(())
                } else {
                    Err(PluginError::message(
                        "session.backend only applies to SessionPlugin::new(); SessionPlugin::sql and SessionPlugin::backend bring their own store, so remove session.backend",
                    ))
                }
            }
            #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
            StoreSource::Database => {
                let session = probe.config::<SessionConfig>()?;
                let app = probe.config::<AppConfig>()?;
                resolve_effective_cookie(probe, &session, &app)?;
                resolve_keys(&session, &app)?;
                select::check_embedded_database(probe, session.backend)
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
        let app = ctx.config::<AppConfig>()?;
        let probe = ctx.process_local_probe()?;
        let base_cookie = resolve_effective_cookie(&probe, &config, &app)?;
        let (installed, scope) = match &mut self.source {
            StoreSource::Configured => {
                let choice = select::choose(&probe, config.backend)?;
                let topology = ctx.require_state::<ProcessTopology>()?;
                let scope = SessionStoreScope::evaluate(&topology, choice.locality());
                let (max_bytes, keys, cookie_keys) = if choice == select::Choice::Cookie {
                    let (max_bytes, cookie_keys) = resolve_cookie_backend(&probe, &config, &app)?;
                    (max_bytes, None, Some(cookie_keys))
                } else {
                    (config.max_record_bytes, resolve_keys(&config, &app)?, None)
                };
                (
                    select::install(
                        choice,
                        &ctx,
                        config.as_ref(),
                        base_cookie,
                        max_bytes,
                        keys,
                        cookie_keys,
                    )
                    .await?,
                    scope,
                )
            }
            StoreSource::Provided { installer, .. } => {
                let keys = resolve_keys(&config, &app)?;
                let install = installer.take().ok_or_else(|| {
                    PluginError::message("session store installer was already consumed")
                })?;
                (
                    install(config.as_ref(), base_cookie, keys)?,
                    evaluated(&mut self.scope)?,
                )
            }
            #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
            StoreSource::Database => {
                let keys = resolve_keys(&config, &app)?;
                (
                    select::install_database(&ctx, config.as_ref(), base_cookie, keys).await?,
                    evaluated(&mut self.scope)?,
                )
            }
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
