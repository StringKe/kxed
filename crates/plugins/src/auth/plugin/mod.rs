mod authz_setup;
mod builder;
mod cleanup;
mod deactivate;
mod login_pages;
mod resolve;
pub(crate) mod store_select;
mod topology;

use cleanup::Janitor;
pub use deactivate::DeactivatePrincipalReport;
pub(crate) use login_pages::LoginPage;
pub use login_pages::LoginPageRegistration;

use crate::auth::engine::{AuthzAuditSink, CedarAuthorizer, EntityStore};
use crate::auth::layer::{transform, AuthRuntime};
use crate::auth::sync::{AppAuthzManifest, ManifestMaterializer};
use crate::auth::{
    AnonymousPaths, AuthConfig, AuthGuard, AuthGuards, AuthMetrics, AuthSessions, AuthStore,
    PasswordVerifier,
};
use kxed_core::audit::{within_actor, Actor, AuditConfig};
use kxed_core::auth::{Authorizer, SchemaFragment};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::{GuardName, ProcessLocalUse, ProcessTopology};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 认证能力标记，供下游插件在 `Plugin::declare` 中声明启动与构建依赖。
pub struct AuthCapability;

impl PluginCapability for AuthCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("AuthPlugin::new(...) or FlyAccountPlugin", "auth"),
    );
}

/// 统一安全插件入口（单段 `[auth]` 配置）：
/// 整合认证（`authn`）、进程内 Cedar 授权引擎与 TPE 过滤（`engine`）、可选 Mesh 同步（`sync`）与 OTP（`otp`）。
#[derive(Default)]
pub struct AuthPlugin {
    password: Option<Arc<PasswordVerifier>>,
    pub(crate) default: AuthGuard,
    guards: Vec<AuthGuard>,
    observers: Vec<crate::auth::observer::SharedObserver>,
    pub(crate) schema_fragments: Vec<SchemaFragment>,
    pub(crate) inline_policies: Vec<String>,
    pub(crate) entity_store: Option<Arc<dyn EntityStore>>,
    pub(crate) authz_audit_sink: Option<Arc<dyn AuthzAuditSink>>,
    pub(crate) custom_cedar: Option<Arc<CedarAuthorizer>>,
    pub(crate) custom_authorizer: Option<Arc<dyn Authorizer>>,
    pub(crate) sync_manifest: Option<AppAuthzManifest>,
    pub(crate) manifest_materializer: Option<Arc<dyn ManifestMaterializer>>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    audit_log: bool,
    #[cfg(any(
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm"),
        feature = "auth-oauth"
    ))]
    pub(super) table_prefix: Option<String>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) auth_tables: Option<crate::auth::stateful::AuthTables>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) authz_tables: Option<crate::auth::engine::store_sql::AuthzTables>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) sql_audit_sink: Option<Arc<crate::auth::engine::SqlAuthzAuditSink>>,
    #[cfg(feature = "auth-oauth")]
    pub(crate) oauth_store: Option<Arc<dyn crate::auth::oauth::OAuthIdentityStore>>,
    #[cfg(feature = "auth-oauth")]
    pub(crate) oauth_tables: Option<crate::auth::oauth::OAuthTables>,
}

impl Plugin for AuthPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<AuthCapability>();
        #[cfg(feature = "auth-session")]
        if self.uses_sessions() {
            dependencies.require_capability::<crate::session::SessionCapability>();
        }
        // 缺少 RedisPlugin 或 SeaOrmPlugin 时由 check_config 输出含 feature 指引的明确报错，此处仅声明拓扑顺序。
        #[cfg(feature = "auth-redis")]
        if self.uses_redis() || self.uses_configured_backend() {
            dependencies.after::<crate::redis::RedisPlugin>();
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        dependencies.after::<crate::seaorm::SeaOrmPlugin>();
        #[cfg(feature = "mesh")]
        dependencies.after::<crate::mesh::MeshPlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(AnonymousPaths::default())?;
        ctx.register_trace_contributor(Arc::new(crate::auth::trace::AuthTraceContributor))?;
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let config = probe.config::<AuthConfig>()?;
        topology::process_local_uses(&self.declared(&config)?, &config.default_guard, probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        self.validate_config(probe)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<AuthConfig>()?;
        let actor_id = ctx.config::<AuditConfig>()?.actor_id_kind();
        let probe = ctx.process_local_probe()?;
        let process_local = self.process_local_surfaces(&probe)?;
        let topology = if process_local.is_empty() {
            None
        } else {
            Some(ctx.require_state::<ProcessTopology>()?)
        };
        topology::provide_two_factor_counter(&ctx, &probe, &process_local, topology.as_deref())?;
        let declared = self.declared(&config)?;
        #[cfg(feature = "auth-session")]
        let peers = crate::auth::stateful::CookiePeers::default();
        #[cfg(feature = "auth-session")]
        let retries = crate::auth::stateful::RetrySlots::default();
        let names: BTreeSet<GuardName> = declared.keys().cloned().collect();
        let login_pages = self.resolve_login_pages(&config, &names, &probe)?;
        let observers = self.observers(&ctx).await?;
        let (events, queue) = crate::auth::observer::channel(&observers);
        if let Some(queue) = queue {
            let dispatch = crate::auth::observer::dispatch(observers, queue, ctx.stop_token());
            ctx.spawn("auth-observer", dispatch)?;
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        let auth_tables = self.resolved_auth_tables()?;
        let mut built = BTreeMap::new();
        for (name, guard) in declared {
            let Some((store, validator)) = &guard.store else {
                continue;
            };
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            let store = store.resolve(&ctx, &name, actor_id, &auth_tables).await?;
            #[cfg(not(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))]
            let store = store.resolve(&ctx, &name, actor_id).await?;
            if let Some(topology) = topology.as_ref().filter(|_| store.is_process_local()) {
                topology::warn_when_clustered(topology, &name);
            }
            let mut sessions = AuthSessions::with_shared(
                name.clone(),
                store.clone(),
                validator.clone(),
                config.stateful_of(&name),
                actor_id,
            )
            .map_err(|error| error.to_string())?;
            sessions = sessions.with_connections(ctx.app_state());
            sessions.events = events.clone();
            #[cfg(feature = "auth-session")]
            if let Some(page) = login_pages.get(&name) {
                sessions = sessions.with_account_routes(page.excluded());
            }
            #[cfg(feature = "auth-session")]
            if guard.sessions {
                if guard.token_only {
                    return Err(PluginError::config(format!(
                        "personal access token guard {name} does not allow Cookie sessions; remove with_sessions()"
                    )));
                }
                sessions = sessions.with_cookie_store(
                    ctx.require_state::<crate::session::SessionReader>()?,
                    peers.clone(),
                    ctx.tasks()?,
                    retries.clone(),
                );
            }
            sessions.health().await.map_err(|error| error.to_string())?;
            built.insert(name, sessions);
        }
        #[cfg(feature = "auth-session")]
        let _ = peers.set(
            built
                .values()
                .filter_map(AuthSessions::cookie_peer)
                .collect(),
        );
        let mut guards = BTreeMap::new();
        if let Some(default) = built.remove(&config.default_guard) {
            guards.insert(config.default_guard.clone(), ctx.provide(default)?);
        }
        guards.extend(
            built
                .into_iter()
                .map(|(name, sessions)| (name, Arc::new(sessions))),
        );
        if let Some(cedar) = self.setup_authorizer(&ctx, &config).await? {
            self.setup_sync(&ctx, &config, cedar)?;
        }
        ctx.provide(kxed_runtime::procedure::DelegationLifetimes::new(
            guards
                .keys()
                .map(|name| (name.clone(), config.stateful_of(name).session_lifetime)),
        ))?;
        let anonymous = ctx.require_state::<AnonymousPaths>()?;
        #[cfg(feature = "mesh")]
        if let Some(mesh_path) = ctx.app_state().get::<crate::mesh::MeshEndpointPath>() {
            anonymous.register_exact(&mesh_path.0)?;
        }
        let registered = anonymous.seal(&config, login_pages)?;
        let transports: Vec<kxed_runtime::procedure::ProcedureTransportEndpoint> = probe
            .published::<kxed_runtime::procedure::ProcedureTransportEndpoint>()
            .cloned()
            .collect();
        let default = config.default_guard.clone();
        let guards = ctx.provide(AuthGuards::new(
            default,
            names,
            guards,
            &config,
            &registered,
            transports,
        ))?;
        let metrics = AuthMetrics::new(guards.default_guard().clone(), guards.declared().cloned())
            .with_store_timeouts(&guards);
        let metrics = ctx.provide(metrics)?;
        let cookie_fallback = ctx.provide(crate::auth::layer::StatelessCookieFallback::default())?;
        ctx.provide(AuthGuards::revalidation(&guards, &cookie_fallback))?;
        ctx.provide(AuthGuards::resolution(&guards))?;
        ctx.provide::<std::sync::Arc<dyn kxed_runtime::procedure::RecentAuthVerifier>>(
            std::sync::Arc::new(crate::auth::recent_auth::ProcedureRecentAuth),
        )?;
        // JWT 密钥与签发方编译只依赖配置，失败按配置错误上报以对齐预检。
        let runtime =
            AuthRuntime::compile(config.as_ref(), guards, metrics, actor_id, cookie_fallback)
                .map_err(PluginError::into_config)?;
        #[cfg(feature = "auth-session")]
        let runtime = runtime.with_session_cookie_clear(session_cookie_clear(&ctx));
        let bearer = runtime.clone();
        ctx.provide(kxed_runtime::procedure::BearerResolution::new(
            move |token: std::sync::Arc<str>| {
                let runtime = bearer.clone();
                async move { runtime.bearer_identity(&token).await }
            },
        ))?;
        let password = ctx.provide(PasswordVerifier::new(config.password, ctx.tasks()?)?)?;
        #[cfg(feature = "auth-oauth")]
        self.setup_oauth_store(&ctx).await?;
        if let Err(error) = ctx.http_transform(HttpStage::Authentication, transform(runtime)) {
            password.close();
            return Err(error);
        }
        self.password = Some(password);
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        if let Some(sink) = self.sql_audit_sink.take() {
            let _ = sink.shutdown().await;
        }
        if let Some(password) = self.password.take() {
            password.close();
        }
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let guards = ctx.require_state::<AuthGuards>()?;
        let config = ctx.config::<AuthConfig>()?;

        #[cfg(feature = "mesh")]
        Self::spawn_sync_reconcile(&ctx, &config)?;

        let Some(mut janitor) = Janitor::new(&guards, &config) else {
            return Ok(());
        };
        let health = ctx.health();
        let stop = ctx.stop_token();
        ctx.spawn(
            "auth-session-cleanup",
            within_actor(Actor::janitor(), async move {
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => return Ok(()),
                        _ = tokio::time::sleep_until(janitor.next_due()) => {}
                    }
                    // 停机信号到达时立即中断慢存储清理，避免挤占后续 Resident 停用预算；未完清理在下一次启动时继续。
                    let healthy = tokio::select! {
                        biased;
                        _ = stop.cancelled() => return Ok(()),
                        healthy = janitor.run_due() => healthy,
                    };
                    if healthy {
                        health.ready();
                    } else {
                        health.not_ready_soft("authentication store unavailable");
                    }
                }
            }),
        )
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        if let Some(sink) = &self.sql_audit_sink {
            let _ = sink.flush().await;
        }
        if let Some(password) = &self.password {
            password.close();
        }
        Ok(())
    }
}

impl Drop for AuthPlugin {
    fn drop(&mut self) {
        if let Some(password) = &self.password {
            password.close();
        }
    }
}

#[cfg(feature = "auth-session")]
fn session_cookie_clear(ctx: &PluginRun) -> Option<crate::auth::layer::SessionCookieClear> {
    let session_cfg = ctx.config::<crate::session::SessionConfig>().ok()?;
    let app_cfg = ctx.config::<kxed_core::crypto::AppConfig>().ok()?;
    let explicit_secure = ctx
        .process_local_probe()
        .ok()
        .and_then(|probe| probe.configured("session.cookie.secure").ok())
        .unwrap_or(false);
    let effective_secure = session_cfg
        .cookie
        .effective_secure(explicit_secure, &app_cfg);
    Some(crate::auth::layer::SessionCookieClear::from_config(
        &session_cfg.cookie,
        effective_secure,
    ))
}
