mod builder;
mod login_pages;

pub(crate) use login_pages::LoginPage;
pub use login_pages::LoginPageRegistration;

use crate::cleanup::Janitor;
use crate::layer::{transform, AuthRuntime};
use crate::{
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

pub struct AuthCapability;

impl PluginCapability for AuthCapability {}

/// `with_*` 配置 `auth.default_guard`；`guard(..)` 追加其他用户体系。
#[derive(Default)]
pub struct AuthPlugin {
    password: Option<Arc<PasswordVerifier>>,
    pub(crate) default: AuthGuard,
    guards: Vec<AuthGuard>,
    observers: Vec<crate::observer::SharedObserver>,
    #[cfg(feature = "storage-sql")]
    audit_log: bool,
}

impl Plugin for AuthPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<AuthCapability>();
        #[cfg(feature = "session")]
        if self.uses_sessions() {
            dependencies.require_capability::<kxed_plugin_session::SessionCapability>();
        }
        // 缺 SeaOrmPlugin 由 check_config 报出带 feature 名的错误，图解析只给出通用的 capability 缺失。
        #[cfg(feature = "storage-sql")]
        if self.uses_database() {
            dependencies.after::<kxed_plugin_seaorm::SeaOrmPlugin>();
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
        crate::topology::process_local_uses(&self.declared(&config)?, &config.default_guard, probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        #[cfg(feature = "storage-sql")]
        if self.uses_database() && !probe.is_registered::<kxed_plugin_seaorm::SeaOrmPlugin>() {
            return Err(PluginError::message(if self.uses_database_records() {
                "AuthPlugin::with_database or with_accounts requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
            } else {
                "AuthPlugin::with_audit_log requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
            }));
        }
        #[cfg(feature = "storage-sql")]
        crate::accounts::require_app_key(&self.default, probe)?;
        let config = probe.config::<AuthConfig>()?;
        let declared = self.declared(&config)?;
        let names: BTreeSet<GuardName> = declared.keys().cloned().collect();
        self.resolve_login_pages(&config, &names, probe)?;
        if !self.uses_sessions() {
            return Ok(());
        }
        #[cfg(feature = "session")]
        {
            let session = probe.config::<kxed_plugin_session::SessionConfig>()?;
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
        #[cfg(not(feature = "session"))]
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
        crate::topology::provide_two_factor_counter(
            &ctx,
            &probe,
            &process_local,
            topology.as_deref(),
        )?;
        let declared = self.declared(&config)?;
        #[cfg(feature = "session")]
        let peers = crate::stateful::CookiePeers::default();
        #[cfg(feature = "session")]
        let retries = crate::stateful::RetrySlots::default();
        let names: BTreeSet<GuardName> = declared.keys().cloned().collect();
        let sources: Vec<_> = declared
            .iter()
            .filter_map(|(name, guard)| Some((name.clone(), guard.access.clone()?)))
            .collect();
        let login_pages = self.resolve_login_pages(&config, &names, &probe)?;
        let observers = self.observers(&ctx).await?;
        let (events, queue) = crate::observer::channel(&observers);
        if let Some(queue) = queue {
            let dispatch = crate::observer::dispatch(observers, queue, ctx.stop_token());
            ctx.spawn("auth-observer", dispatch)?;
        }
        let mut built = BTreeMap::new();
        for (name, guard) in declared {
            let Some((store, validator)) = &guard.store else {
                continue;
            };
            let store = store.resolve(&ctx, &name, actor_id).await?;
            if let Some(topology) = topology.as_ref().filter(|_| store.is_process_local()) {
                crate::topology::warn_when_clustered(topology, &name);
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
            #[cfg(feature = "session")]
            if let Some(page) = login_pages.get(&name) {
                sessions = sessions.with_account_routes(page.excluded());
            }
            #[cfg(feature = "session")]
            if guard.sessions {
                sessions = sessions.with_cookie_store(
                    ctx.require_state::<kxed_plugin_session::SessionReader>()?,
                    peers.clone(),
                    ctx.tasks()?,
                    retries.clone(),
                );
            }
            sessions.health().await.map_err(|error| error.to_string())?;
            built.insert(name, sessions);
        }
        #[cfg(feature = "session")]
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
        ctx.provide(crate::scope::access_registry(sources, &guards, &config))?;
        let registered = ctx
            .require_state::<AnonymousPaths>()?
            .seal(&config, login_pages)?;
        let default = config.default_guard.clone();
        let guards = ctx.provide(AuthGuards::new(
            default,
            names,
            guards,
            &config,
            &registered,
        ))?;
        let metrics = AuthMetrics::new(guards.default_guard().clone(), guards.declared().cloned())
            .with_store_timeouts(&guards);
        let metrics = ctx.provide(metrics)?;
        ctx.provide(AuthGuards::revalidation(&guards))?;
        // JWT key 与 issuer 的编译只读配置，失败与预检的结论同为配置错误。
        let runtime = AuthRuntime::compile(config.as_ref(), guards, metrics, actor_id)
            .map_err(PluginError::into_config)?;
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
                    // WHY: drain 在 Resident 之前逐 plugin 等 managed task，卡住的存储调用不能吃掉实体 deactivate 的预算；中断的清理由下次启动重做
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
