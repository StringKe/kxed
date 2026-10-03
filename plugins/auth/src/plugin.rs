use crate::cleanup::Janitor;
use crate::layer::{transform, AuthRuntime};
use crate::scope::ScopedAccess;
use crate::{
    AuthConfig, AuthGuard, AuthGuards, AuthMetrics, AuthSessionValidator, AuthSessions, AuthStore,
    PasswordVerifier,
};
use kxed_core::access::{GuardAccess, GuardAccessRegistry};
use kxed_core::audit::{as_actor, Actor, AuditConfig};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginDrain, PluginFuture,
    PluginReady, PluginResult, PluginShutdown, PluginStart,
};
use kxed_core::GuardName;
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct AuthCapability;

impl PluginCapability for AuthCapability {}

/// `with_*` 配置 `auth.default_guard`；`guard(..)` 追加其他用户体系。
#[derive(Default)]
pub struct AuthPlugin {
    password: Option<Arc<PasswordVerifier>>,
    default: AuthGuard,
    guards: Vec<AuthGuard>,
}

impl AuthPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_store(mut self, store: Arc<dyn AuthStore>) -> Self {
        self.default.store = Some(store);
        self
    }

    pub fn with_validator(mut self, validator: Arc<dyn AuthSessionValidator>) -> Self {
        self.default.validator = Some(validator);
        self
    }

    pub fn with_access(mut self, access: Arc<dyn GuardAccess>) -> Self {
        self.default.access = Some(access);
        self
    }

    #[cfg(feature = "session")]
    #[cfg_attr(docsrs, doc(cfg(feature = "session")))]
    pub fn with_sessions(mut self) -> Self {
        self.default.sessions = true;
        self
    }

    pub fn guard(mut self, guard: AuthGuard) -> Self {
        self.guards.push(guard);
        self
    }

    fn uses_sessions(&self) -> bool {
        #[cfg(feature = "session")]
        return std::iter::once(&self.default)
            .chain(&self.guards)
            .any(|guard| guard.sessions);
        #[cfg(not(feature = "session"))]
        false
    }

    /// 按配置补全默认 guard 的名字，并拒绝重复或配置里引用了却没有声明的 guard。
    fn declared(&self, config: &AuthConfig) -> PluginResult<BTreeMap<GuardName, &AuthGuard>> {
        let mut declared = BTreeMap::new();
        if !self.default.is_empty()
            || !self
                .guards
                .iter()
                .any(|guard| guard.name.as_ref() == Some(&config.default_guard))
        {
            declared.insert(config.default_guard.clone(), &self.default);
        }
        for guard in &self.guards {
            let name = guard
                .name
                .clone()
                .ok_or("an additional guard requires a name")?;
            if declared.insert(name.clone(), guard).is_some() {
                return Err(format!("authentication guard {name} is declared twice").into());
            }
        }
        let referenced = config
            .guards
            .keys()
            .chain(config.guard_paths.iter().map(|rule| &rule.guard))
            .chain(config.jwt_guards());
        for name in referenced {
            if !declared.contains_key(name) {
                return Err(
                    format!("authentication guard {name} is configured but not declared").into(),
                );
            }
        }
        // 外部 issuer 的 sub 与本地认证记录的 subject 同名即同一身份，只有显式写出 guard 才算有意共用。
        if let Some(name) = config.implicit_jwt_guard() {
            if declared
                .get(name)
                .is_some_and(|guard| guard.store.is_some())
            {
                return Err(format!("JWT identities default to guard {name}, which also owns an AuthStore; set auth.jwt.guard or auth.jwt.keys[].guard explicitly").into());
            }
        }
        Ok(declared)
    }
}

impl Plugin for AuthPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<AuthCapability>();
        #[cfg(feature = "session")]
        if self.uses_sessions() {
            dependencies.require_capability::<kxed_plugin_session::SessionCapability>();
        }
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<AuthConfig>()?;
            let actor_id = ctx.config::<AuditConfig>()?.actor_id_kind();
            let declared = self.declared(&config)?;
            if self.uses_sessions() {
                #[cfg(feature = "session")]
                {
                    let cookie = ctx.config::<kxed_plugin_session::SessionConfig>()?;
                    if !cookie.cookie.http_only || cookie.cookie.path != "/" {
                        return Err(
                            "authentication requires an HTTP-only session cookie with path=/"
                                .into(),
                        );
                    }
                }
            }
            #[cfg(feature = "session")]
            let peers = crate::stateful::CookiePeers::default();
            #[cfg(feature = "session")]
            let retries = crate::stateful::RetrySlots::default();
            let names = declared.keys().cloned().collect();
            let sources: Vec<_> = declared
                .iter()
                .filter_map(|(name, guard)| Some((name.clone(), guard.access.clone()?)))
                .collect();
            let mut built = BTreeMap::new();
            for (name, guard) in declared {
                if guard.validator.is_some() && guard.store.is_none() {
                    return Err(format!(
                        "authentication guard {name} has a validator without an AuthStore"
                    )
                    .into());
                }
                let Some(store) = &guard.store else {
                    #[cfg(feature = "session")]
                    if guard.sessions {
                        return Err(format!(
                            "session authentication for guard {name} requires an AuthStore"
                        )
                        .into());
                    }
                    continue;
                };
                let mut sessions = AuthSessions::new(
                    name.clone(),
                    store.clone(),
                    config.stateful_for(name.as_str()),
                    actor_id,
                )
                .map_err(|error| error.to_string())?;
                match &guard.validator {
                    Some(validator) => sessions = sessions.with_validator(validator.clone()),
                    None => tracing::warn!(
                        guard = %name,
                        "authentication guard has an AuthStore without an AuthSessionValidator: disabling or deleting an account does not invalidate issued tokens or sessions until they are revoked"
                    ),
                }
                #[cfg(feature = "session")]
                if guard.sessions {
                    sessions = sessions.with_cookie_store(
                        ctx.require_state::<kxed_plugin_session::SessionStoreHandle>()?,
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
            let mut access = GuardAccessRegistry::new();
            for (name, inner) in sources {
                let timeout = config.stateful_for(name.as_str()).operation_timeout_seconds;
                let source: Arc<dyn GuardAccess> = match guards.get(&name) {
                    Some(sessions) => Arc::new(ScopedAccess {
                        inner,
                        sessions: sessions.clone(),
                    }),
                    None => inner,
                };
                access.register(name, source, std::time::Duration::from_secs(timeout));
            }
            ctx.provide(access)?;
            let default = config.default_guard.clone();
            let guards = ctx.provide(AuthGuards::new(default, names, guards, &config))?;
            let metrics =
                AuthMetrics::new(guards.default_guard().clone(), guards.declared().cloned())
                    .with_store_timeouts(&guards);
            let metrics = ctx.provide(metrics)?;
            let runtime = AuthRuntime::compile(config.as_ref(), guards, metrics, actor_id)?;
            let password = ctx.provide(PasswordVerifier::new(config.password, ctx.tasks()?))?;
            if let Err(error) = ctx.http_transform(HttpStage::Authentication, transform(runtime)) {
                password.close();
                return Err(error);
            }
            self.password = Some(password);
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(password) = self.password.take() {
                password.close();
            }
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let guards = ctx.require_state::<AuthGuards>()?;
            let config = ctx.config::<AuthConfig>()?;
            let Some(mut janitor) = Janitor::new(&guards, &config) else {
                return Ok(());
            };
            let health = ctx.health();
            let stop = ctx.stop_token();
            ctx.spawn(
                "auth-session-cleanup",
                as_actor(Actor::janitor(), async move {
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
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(password) = &self.password {
                password.close();
            }
            Ok(())
        })
    }
}

impl Drop for AuthPlugin {
    fn drop(&mut self) {
        if let Some(password) = &self.password {
            password.close();
        }
    }
}
