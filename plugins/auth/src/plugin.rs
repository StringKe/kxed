use crate::layer::{transform, AuthRuntime};
use crate::{AuthConfig, AuthSessionValidator, AuthSessions, AuthStore, PasswordVerifier};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginDrain, PluginFuture,
    PluginReady, PluginShutdown, PluginStart,
};
use std::sync::Arc;

pub struct AuthCapability;

impl PluginCapability for AuthCapability {}

#[derive(Default)]
pub struct AuthPlugin {
    password: Option<Arc<PasswordVerifier>>,
    store: Option<Arc<dyn AuthStore>>,
    validator: Option<Arc<dyn AuthSessionValidator>>,
    #[cfg(feature = "session")]
    sessions: bool,
}

impl AuthPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_store(mut self, store: Arc<dyn AuthStore>) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_validator(mut self, validator: Arc<dyn AuthSessionValidator>) -> Self {
        self.validator = Some(validator);
        self
    }

    #[cfg(feature = "session")]
    pub fn with_sessions(mut self) -> Self {
        self.sessions = true;
        self
    }
}

impl Plugin for AuthPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<AuthCapability>();
        #[cfg(feature = "session")]
        if self.sessions {
            dependencies.require_capability::<kxed_plugin_session::SessionCapability>();
        }
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<AuthConfig>()?;
            if self.validator.is_some() && self.store.is_none() {
                return Err("an authentication validator requires an AuthStore".into());
            }
            #[cfg(feature = "session")]
            if self.sessions && self.store.is_none() {
                return Err("session authentication requires an AuthStore".into());
            }
            let sessions = if let Some(store) = &self.store {
                let mut sessions = AuthSessions::new(store.clone(), config.stateful)
                    .map_err(|error| error.to_string())?;
                if let Some(validator) = &self.validator {
                    sessions = sessions.with_validator(validator.clone());
                }
                #[cfg(feature = "session")]
                if self.sessions {
                    let cookie = ctx.config::<kxed_plugin_session::SessionConfig>()?;
                    if !cookie.cookie.http_only || cookie.cookie.path != "/" {
                        return Err(
                            "authentication requires an HTTP-only session cookie with path=/"
                                .into(),
                        );
                    }
                    sessions = sessions
                        .with_cookie_store(ctx.state::<kxed_plugin_session::SessionStoreHandle>()?);
                }
                sessions.health().await.map_err(|error| error.to_string())?;
                Some(ctx.provide(sessions)?)
            } else {
                None
            };
            let runtime = AuthRuntime::compile(config.as_ref(), sessions)?;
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
            if self.store.is_none() {
                return Ok(());
            }
            let auth = ctx.state::<AuthSessions>()?;
            let config = ctx.config::<AuthConfig>()?.stateful;
            let health = ctx.health();
            let stop = ctx.stop_token();
            ctx.spawn("auth-session-cleanup", async move {
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => return Ok(()),
                        _ = tokio::time::sleep(std::time::Duration::from_secs(config.cleanup_interval_seconds)) => {}
                    }
                    match auth.prune(config.cleanup_batch_size).await {
                        Ok(_) => health.ready(),
                        Err(_) => health.not_ready_soft("authentication store cleanup failed"),
                    }
                }
            })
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
