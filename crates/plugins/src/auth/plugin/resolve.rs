use super::login_pages::{self, LoginPage, LoginPageRegistration};
use super::AuthPlugin;
use crate::auth::{AuthConfig, AuthGuard};
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_core::GuardName;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
use std::sync::Arc;

impl AuthPlugin {
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) fn resolved_auth_tables(&self) -> PluginResult<crate::auth::stateful::AuthTables> {
        if let Some(tables) = &self.auth_tables {
            tables
                .validate()
                .map_err(|err| kxed_core::plugin::PluginError::config(err.to_string()))?;
            return Ok(tables.clone());
        }
        if let Some(prefix) = &self.table_prefix {
            return crate::auth::stateful::AuthTables::with_prefix(prefix)
                .map_err(|err| kxed_core::plugin::PluginError::config(err.to_string()));
        }
        Ok(crate::auth::stateful::AuthTables::default())
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) fn resolved_authz_tables(
        &self,
    ) -> PluginResult<crate::auth::engine::store_sql::AuthzTables> {
        if let Some(tables) = &self.authz_tables {
            tables
                .validate()
                .map_err(|err| kxed_core::plugin::PluginError::config(err.to_string()))?;
            return Ok(tables.clone());
        }
        if let Some(prefix) = &self.table_prefix {
            return crate::auth::engine::store_sql::AuthzTables::with_prefix(prefix)
                .map_err(|err| kxed_core::plugin::PluginError::config(err.to_string()));
        }
        Ok(crate::auth::engine::store_sql::AuthzTables::default())
    }

    #[cfg(feature = "auth-oauth")]
    pub(super) fn resolved_oauth_tables(&self) -> PluginResult<crate::auth::oauth::OAuthTables> {
        if let Some(tables) = &self.oauth_tables {
            tables
                .validate()
                .map_err(|err| kxed_core::plugin::PluginError::config(err.to_string()))?;
            return Ok(tables.clone());
        }
        if let Some(prefix) = &self.table_prefix {
            return crate::auth::oauth::OAuthTables::with_prefix(prefix)
                .map_err(|err| kxed_core::plugin::PluginError::config(err.to_string()));
        }
        Ok(crate::auth::oauth::OAuthTables::default())
    }

    pub(super) async fn observers(
        &self,
        ctx: &kxed_core::plugin::PluginRun,
    ) -> PluginResult<Vec<crate::auth::observer::SharedObserver>> {
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        if self.audit_log && !kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
            let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
            let log =
                crate::auth::observer::audit_log::AuditLog::checked((*database).clone()).await?;
            return Ok(self
                .observers
                .iter()
                .cloned()
                .chain([Arc::new(log) as _])
                .collect());
        }
        let _ = ctx;
        Ok(self.observers.clone())
    }

    pub(super) fn uses_sessions(&self) -> bool {
        #[cfg(feature = "auth-session")]
        return std::iter::once(&self.default)
            .chain(&self.guards)
            .any(|guard| guard.sessions);
        #[cfg(not(feature = "auth-session"))]
        false
    }

    #[cfg(feature = "auth-redis")]
    pub(super) fn uses_configured_backend(&self) -> bool {
        std::iter::once(&self.default)
            .chain(&self.guards)
            .any(AuthGuard::uses_configured_backend)
    }

    #[cfg(feature = "auth-redis")]
    pub(super) fn uses_redis(&self) -> bool {
        std::iter::once(&self.default)
            .chain(&self.guards)
            .any(AuthGuard::uses_redis)
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) fn uses_database(&self) -> bool {
        self.audit_log || self.uses_database_records()
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) fn uses_database_records(&self) -> bool {
        std::iter::once(&self.default)
            .chain(&self.guards)
            .any(AuthGuard::uses_database)
    }

    pub(super) fn resolve_login_pages(
        &self,
        config: &AuthConfig,
        declared: &BTreeSet<GuardName>,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<BTreeMap<GuardName, LoginPage>> {
        let application = std::iter::once(&self.default)
            .chain(&self.guards)
            .filter_map(|guard| {
                let login = guard.login_page.as_deref()?;
                Some((guard.name.as_ref(), login, guard.account_routes.as_slice()))
            });
        let plugins = probe
            .published::<LoginPageRegistration>()
            .map(LoginPageRegistration::parts);
        let scoped = match probe.published::<login_pages::AdminLoginHosts>().next() {
            Some(hosts) => probe
                .published::<LoginPageRegistration>()
                .filter(|page| page.admin_hosts())
                .map(|page| (page.parts().1.to_owned(), hosts.clone()))
                .collect(),
            None => BTreeMap::new(),
        };
        login_pages::resolve(config, declared, application.chain(plugins), &scoped)
    }

    pub(super) fn declared(
        &self,
        config: &AuthConfig,
    ) -> PluginResult<BTreeMap<GuardName, &AuthGuard>> {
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
        // 外部签发方的 `sub` 与本地认证记录共享同一身份空间时，要求配置显式指定 guard 以确认合用意图。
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

    pub(super) fn validate_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        #[cfg(feature = "auth-oauth")]
        self.resolved_oauth_tables()?;
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        {
            self.resolved_auth_tables()?;
            self.resolved_authz_tables()?;
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        if self.uses_database() && !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            return Err(kxed_core::plugin::PluginError::message(
                if self.uses_database_records() {
                    "AuthPlugin::with_database requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
                } else {
                    "AuthPlugin::with_audit_log requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
                },
            ));
        }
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
                return Err(kxed_core::plugin::PluginError::config(format!(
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
}

#[cfg(all(
    test,
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))
))]
mod table_prefix_tests {
    use super::AuthPlugin;
    use crate::auth::engine::store_sql::AuthzTables;
    use crate::auth::stateful::AuthTables;

    #[test]
    fn table_prefix_links_auth_and_authz_tables_and_allows_per_table_override() {
        let plugin = AuthPlugin::new().with_table_prefix("acme");
        let auth_tables = plugin.resolved_auth_tables().unwrap();
        let authz_tables = plugin.resolved_authz_tables().unwrap();
        assert_eq!(auth_tables.subjects, "acme_auth_subjects");
        assert_eq!(auth_tables.records, "acme_auth_records");
        assert_eq!(authz_tables.entities, "acme_auth_entities");
        assert_eq!(authz_tables.edges, "acme_auth_edges");
        assert_eq!(authz_tables.policies, "acme_auth_policies");

        let custom_auth = AuthTables::new("custom_subjects", "custom_records").unwrap();
        let custom_authz =
            AuthzTables::new("custom_entities", "custom_edges", "custom_policies").unwrap();
        let overridden = AuthPlugin::new()
            .with_table_prefix("acme")
            .with_auth_tables(custom_auth.clone())
            .with_authz_tables(custom_authz.clone());
        assert_eq!(overridden.resolved_auth_tables().unwrap(), custom_auth);
        assert_eq!(overridden.resolved_authz_tables().unwrap(), custom_authz);

        let invalid = AuthPlugin::new().with_table_prefix("1invalid");
        assert!(invalid.resolved_auth_tables().is_err());
        assert!(invalid.resolved_authz_tables().is_err());

        #[cfg(feature = "auth-oauth")]
        {
            let oauth_tables = plugin.resolved_oauth_tables().unwrap();
            assert_eq!(oauth_tables.identities, "acme_oauth_identities");

            let custom_oauth =
                crate::auth::oauth::OAuthTables::new("custom_oauth_identities").unwrap();
            let overridden_oauth = AuthPlugin::new()
                .with_table_prefix("acme")
                .with_oauth_tables(custom_oauth.clone());
            assert_eq!(
                overridden_oauth.resolved_oauth_tables().unwrap(),
                custom_oauth
            );
            assert!(invalid.resolved_oauth_tables().is_err());
        }
    }
}
