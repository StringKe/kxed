use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::{self, CookieKeys, CookieSessionKeys};
use crate::session::layer::InstalledStore;
use crate::session::overrides::SessionOverrides;
use crate::session::{SessionConfig, SessionStoreScope};
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{PluginError, PluginResult, ProcessLocalProbe};
use kxed_core::SecretString;

pub(super) type StoreInstaller = Box<
    dyn FnOnce(&SessionConfig, CookieSpec, Option<CookieKeys>) -> PluginResult<InstalledStore>
        + Send,
>;

pub(super) fn resolve_keys(
    session: &SessionConfig,
    app: &AppConfig,
    shared_key: Option<&SecretString>,
) -> PluginResult<Option<CookieKeys>> {
    cookie_keys::resolve(session, app, shared_key).map_err(PluginError::config)
}

pub(super) fn resolve_effective_cookie(
    probe: &ProcessLocalProbe,
    session: &SessionConfig,
    app: &AppConfig,
    overrides: &SessionOverrides,
) -> PluginResult<CookieSpec> {
    let name = probe.configured("session.cookie.name")?;
    let secure = probe.configured("session.cookie.secure")?;
    let spec = overrides.apply_to_cookie(session.cookie.effective_spec(name, secure, app));
    spec.validate().map_err(PluginError::config)?;
    Ok(spec)
}

pub(super) fn resolve_cookie_backend(
    probe: &ProcessLocalProbe,
    session: &SessionConfig,
    app: &AppConfig,
    shared_key: Option<&SecretString>,
) -> PluginResult<(usize, CookieSessionKeys)> {
    let explicit_max = probe.configured("session.max_record_bytes")?;
    let max_bytes = session
        .effective_max_record_bytes(explicit_max)
        .map_err(PluginError::config)?;
    let explicit_mode = probe.configured("session.cookie.protection.mode")?;
    let keys = cookie_keys::resolve_cookie_session(session, explicit_mode, app, shared_key)
        .map_err(PluginError::config)?;
    Ok((max_bytes, keys))
}

pub(super) fn evaluated(scope: &mut Option<SessionStoreScope>) -> PluginResult<SessionStoreScope> {
    scope
        .take()
        .ok_or_else(|| PluginError::message("session store scope was not evaluated in build"))
}
