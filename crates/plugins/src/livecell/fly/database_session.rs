use crate::auth::{AuthBackendKind, AuthConfig, AuthGuard, AuthPlugin, SharedAuthStore};
use crate::livecell::fly::FlyAccounts;
use crate::session::{SessionBackendKind, SessionConfig, SessionPlugin};
use kxed_core::access::SharedGuardAccess;
use kxed_core::plugin::{Plugin, PluginError, PluginResult, ProcessLocalProbe};
use std::sync::Arc;

pub(super) enum SessionMode {
    Database,
    #[cfg(feature = "auth-redis")]
    Redis,
    CustomStore(SharedAuthStore),
}

impl SessionMode {
    pub(super) fn is_database(&self) -> bool {
        matches!(self, Self::Database)
    }

    pub(super) fn assemble_auth(
        &self,
        accounts: &Arc<FlyAccounts>,
        access: Option<&SharedGuardAccess>,
        guards: &[AuthGuard],
        audit_log: bool,
    ) -> AuthPlugin {
        let validator = accounts.clone();
        let access = access
            .cloned()
            .unwrap_or_else(|| SharedGuardAccess::new(validator.clone()));
        let with_store = |guard: AuthGuard| match self {
            Self::Database => guard.with_database(validator.clone()),
            #[cfg(feature = "auth-redis")]
            Self::Redis => guard.with_redis(validator.clone()),
            Self::CustomStore(store) => guard.with_store(store.clone(), validator.clone()),
        };
        let auth = match accounts.guard() {
            None => {
                let mut auth = AuthPlugin::new();
                auth.default = with_store(AuthGuard::default())
                    .with_sessions()
                    .with_access(access);
                auth
            }
            Some(name) => AuthPlugin::new().guard(
                with_store(AuthGuard::from(name.clone()))
                    .with_sessions()
                    .with_access(access),
            ),
        };
        let auth = guards.iter().cloned().fold(auth, AuthPlugin::guard);
        if audit_log {
            auth.with_audit_log()
        } else {
            auth
        }
    }
}

pub(super) fn is_redis_auth_backend(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(probe.config::<AuthConfig>()?.backend == AuthBackendKind::Redis)
}

pub(super) fn check_database_session_backend(probe: &ProcessLocalProbe) -> PluginResult {
    if !is_redis_auth_backend(probe)?
        && probe.configured("session.backend")?
        && probe.config::<SessionConfig>()?.backend != SessionBackendKind::Database
    {
        return Err(PluginError::message("Fly accounts store sessions in the SeaOrmPlugin database, so session.backend must be left unset or set to \"database\""));
    }
    Ok(())
}

pub(super) fn check_session_plugin(
    mode: &SessionMode,
    session: &SessionPlugin,
    probe: &ProcessLocalProbe,
) -> PluginResult {
    if mode.is_database() && is_redis_auth_backend(probe)? {
        SessionPlugin::new().check_config(probe)
    } else {
        session.check_config(probe)
    }
}
