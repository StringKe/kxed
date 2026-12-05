mod builder;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod builtins;
mod cleanup;
mod login_pages;
pub(crate) mod store_select;
mod topology;

use cleanup::Janitor;
pub(crate) use login_pages::LoginPage;
pub use login_pages::LoginPageRegistration;

use crate::auth::layer::{transform, AuthRuntime};
use crate::auth::{
    AnonymousPaths, AuthConfig, AuthGuard, AuthGuards, AuthMetrics, AuthSessions, AuthStore,
    PasswordVerifier,
};
use kxed_core::audit::{within_actor, Actor, AuditConfig};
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

/// 内置密码账户表能力标记：仅在显式调用 `AuthPlugin::with_accounts` 时声明与发布，用于按需激活 `auth.login` 与 `auth.login_two_factor` 等内置账户 procedure。
pub struct BuiltinAccountsCapability;

impl PluginCapability for BuiltinAccountsCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("AuthPlugin::accounts()", "auth-accounts"),
    );
}

/// 认证插件入口：管理有状态令牌与会话、JWT 校验、Argon2id 密码运算、两步验证以及可选的内置 SeaORM 账户表。
/// `with_*` 方法配置默认守卫（`auth.default_guard`），[`Self::guard`] 追加具名守卫。
#[derive(Default)]
pub struct AuthPlugin {
    password: Option<Arc<PasswordVerifier>>,
    pub(crate) default: AuthGuard,
    guards: Vec<AuthGuard>,
    observers: Vec<crate::auth::observer::SharedObserver>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    audit_log: bool,
}

impl Plugin for AuthPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<AuthCapability>();
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        if self.uses_builtin_accounts() {
            dependencies.provide_capability::<BuiltinAccountsCapability>();
            dependencies.publish(BuiltinAccountsCapability);
        }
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
        if self.uses_database() || self.uses_configured_backend() {
            dependencies.after::<crate::seaorm::SeaOrmPlugin>();
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(AnonymousPaths::default())?;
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
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        if self.uses_database() && !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            return Err(PluginError::message(if self.uses_database_records() {
                "AuthPlugin::with_database or with_accounts requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
            } else {
                "AuthPlugin::with_audit_log requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
            }));
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        crate::auth::accounts::require_app_key(&self.default, probe)?;
        let config = probe.config::<AuthConfig>()?;
        let declared = self.declared(&config)?;
        for guard in declared.values() {
            if let Some((store, _)) = &guard.store {
                store.check_config(probe)?;
            }
        }
        let names: BTreeSet<GuardName> = declared.keys().cloned().collect();
        self.resolve_login_pages(&config, &names, probe)?;
        if !self.uses_sessions() {
            return Ok(());
        }
        #[cfg(feature = "auth-session")]
        {
            if let Some((name, _)) = declared
                .iter()
                .find(|(_, guard)| guard.token_only && guard.sessions)
            {
                return Err(PluginError::config(format!(
                    "personal access token guard {name} does not allow Cookie sessions; remove with_sessions()"
                )));
            }
            let session = probe.config::<crate::session::SessionConfig>()?;
            if !session.cookie.http_only || session.cookie.path != "/" {
                return Err(
                    "authentication requires an HTTP-only session cookie with path=/".into(),
                );
            }
            let storeless = declared
                .iter()
                .find(|(_, guard)| guard.sessions && guard.store.is_none());
            if let Some((name, _)) = storeless {
                return Err(format!(
                    "session authentication for guard {name} requires an AuthStore"
                )
                .into());
            }
        }
        #[cfg(not(feature = "auth-session"))]
        let _ = declared;
        Ok(())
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
        let sources: Vec<_> = declared
            .iter()
            .filter_map(|(name, guard)| Some((name.clone(), guard.access.clone()?)))
            .collect();
        let login_pages = self.resolve_login_pages(&config, &names, &probe)?;
        let observers = self.observers(&ctx).await?;
        let (events, queue) = crate::auth::observer::channel(&observers);
        if let Some(queue) = queue {
            let dispatch = crate::auth::observer::dispatch(observers, queue, ctx.stop_token());
            ctx.spawn("auth-observer", dispatch)?;
        }
        let mut built = BTreeMap::new();
        for (name, guard) in declared {
            let Some((store, validator)) = &guard.store else {
                continue;
            };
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
        ctx.provide(crate::auth::scope::access_registry(
            sources, &guards, &config,
        ))?;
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
        ctx.provide(AuthGuards::revalidation(&guards))?;
        ctx.provide(AuthGuards::resolution(&guards))?;
        ctx.provide::<std::sync::Arc<dyn kxed_runtime::procedure::RecentAuthVerifier>>(
            std::sync::Arc::new(crate::auth::recent_auth::ProcedureRecentAuth),
        )?;
        let cookie_fallback = ctx.provide(crate::auth::layer::StatelessCookieFallback::default())?;
        // JWT 密钥与签发方编译只依赖配置，失败按配置错误上报以对齐预检。
        let runtime =
            AuthRuntime::compile(config.as_ref(), guards, metrics, actor_id, cookie_fallback)
                .map_err(PluginError::into_config)?;
        let bearer = runtime.clone();
        ctx.provide(kxed_runtime::procedure::BearerResolution::new(
            move |token: std::sync::Arc<str>| {
                let runtime = bearer.clone();
                async move { runtime.bearer_identity(&token).await }
            },
        ))?;
        let password = ctx.provide(PasswordVerifier::new(config.password, ctx.tasks()?)?)?;
        if let Err(error) = ctx.http_transform(HttpStage::Authentication, transform(runtime)) {
            password.close();
            return Err(error);
        }
        self.password = Some(password);
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(password) = self.password.take() {
            password.close();
        }
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let guards = ctx.require_state::<AuthGuards>()?;
        let config = ctx.config::<AuthConfig>()?;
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
