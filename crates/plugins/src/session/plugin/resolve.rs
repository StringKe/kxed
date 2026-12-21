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

pub(super) fn check_provided_config(probe: &ProcessLocalProbe) -> PluginResult {
    let session = probe.config::<SessionConfig>()?;
    let app = probe.config::<AppConfig>()?;
    let overrides = crate::session::overrides::resolve_overrides(probe, None)?;
    resolve_effective_cookie(probe, &session, &app, &overrides)?;
    resolve_keys(&session, &app, overrides.shared_key.as_ref())?;
    if !probe.configured("session.backend")? {
        Ok(())
    } else {
        Err(PluginError::message(
            "session.backend only applies to SessionPlugin::new(); SessionPlugin::sql and SessionPlugin::backend bring their own store, so remove session.backend",
        ))
    }
}

#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
pub(super) fn check_embedded_db_config(probe: &ProcessLocalProbe) -> PluginResult {
    let session = probe.config::<SessionConfig>()?;
    let app = probe.config::<AppConfig>()?;
    let overrides = crate::session::overrides::resolve_overrides(probe, None)?;
    resolve_effective_cookie(probe, &session, &app, &overrides)?;
    resolve_keys(&session, &app, overrides.shared_key.as_ref())?;
    crate::session::store::select::check_embedded_database(probe, session.backend)
}

pub(super) fn check_embedded_cookie_config(probe: &ProcessLocalProbe) -> PluginResult {
    let session = probe.config::<SessionConfig>()?;
    let app = probe.config::<AppConfig>()?;
    let overrides = crate::session::overrides::resolve_overrides(probe, None)?;
    resolve_effective_cookie(probe, &session, &app, &overrides)?;
    resolve_cookie_backend(probe, &session, &app, overrides.shared_key.as_ref())?;
    crate::session::store::select::check_embedded_cookie(probe, session.backend)
}

pub(super) fn evaluated(scope: &mut Option<SessionStoreScope>) -> PluginResult<SessionStoreScope> {
    scope
        .take()
        .ok_or_else(|| PluginError::message("session store scope was not evaluated in build"))
}

#[cfg(all(
    any(feature = "session-sql", all(feature = "session", feature = "seaorm")),
    feature = "seaorm-migration"
))]
pub(super) fn publish_sql_migrations(
    dependencies: &mut kxed_core::plugin::PluginDeclaration,
    tables: &Result<crate::session::SessionTables, kxed_core::database::TableNameError>,
    active: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let Ok(tables) = tables.as_ref() else {
        return;
    };
    let tables = tables.clone();
    let active = std::sync::Arc::clone(active);
    dependencies.publish(crate::seaorm::PluginMigrations::new(
        "session",
        crate::seaorm::PRIORITY_PLUGIN,
        move || {
            if active.load(std::sync::atomic::Ordering::Acquire) {
                crate::session::session_migrations_with_tables(tables.clone())
            } else {
                Vec::new()
            }
        },
    ));
}
