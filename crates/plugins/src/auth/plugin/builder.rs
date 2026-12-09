use super::login_pages::{self, LoginPage, LoginPageRegistration};
use super::AuthPlugin;
use crate::auth::engine::{AuthzAuditSink, CedarAuthorizer, EntityStore};
use crate::auth::{AuthConfig, AuthGuard, AuthObserver, AuthSessionValidator, AuthStore};
use kxed_core::auth::{Authorizer, SchemaFragment};
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_core::GuardName;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

impl AuthPlugin {
    /// 创建默认认证插件实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 为默认 guard 配置认证记录存储与账户状态校验器，详见 [`AuthGuard::with_store`]。
    pub fn with_store(
        mut self,
        store: impl AuthStore,
        validator: impl AuthSessionValidator,
    ) -> Self {
        self.default = std::mem::take(&mut self.default).with_store(store, validator);
        self
    }

    /// 按配置 `auth.backend`（`memory`、`redis`/`valkey`、`database`/`sql`）为默认 guard 自动装配认证记录存储，详见 [`AuthGuard::with_backend`]。
    pub fn with_backend(mut self, validator: impl AuthSessionValidator) -> Self {
        self.default = std::mem::take(&mut self.default).with_backend(validator);
        self
    }

    /// 将默认 guard 的认证记录存入 `RedisPlugin` 连接的 Redis / Valkey 实例，详见 [`AuthGuard::with_redis`]。
    #[cfg(feature = "auth-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
    pub fn with_redis(mut self, validator: impl AuthSessionValidator) -> Self {
        self.default = std::mem::take(&mut self.default).with_redis(validator);
        self
    }

    /// 将默认 guard 的认证记录存入 `SeaOrmPlugin` 连接的数据库并在启动时自动建表，详见 [`AuthGuard::with_database`]。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_database(mut self, validator: impl AuthSessionValidator) -> Self {
        self.default = std::mem::take(&mut self.default).with_database(validator);
        self
    }

    /// 注册 Cedar Schema 片段（主体、资源与动作声明），启动期汇总并严格校验。
    pub fn with_schema_fragment(mut self, fragment: SchemaFragment) -> Self {
        self.schema_fragments.push(fragment);
        self
    }

    /// 追加内联 Cedar 策略源码（与 `auth.policies_dir` 中的 `*.cedar` 文件合并编译）。
    pub fn with_policies(mut self, policies: impl Into<String>) -> Self {
        self.inline_policies.push(policies.into());
        self
    }

    /// 指定统一授权引擎使用的 `EntityStore`（默认按配置自动使用内存/SQL/Redis 后端）。
    pub fn with_entity_store(mut self, store: Arc<dyn EntityStore>) -> Self {
        self.entity_store = Some(store);
        self
    }

    /// 指定授权决策与变更审计接收器（默认全量写入 `TracingAuthzAuditSink`）。
    pub fn with_authz_audit_sink(mut self, sink: Arc<dyn AuthzAuditSink>) -> Self {
        self.authz_audit_sink = Some(sink);
        self
    }

    /// 直接注入外部预构建的 [`CedarAuthorizer`] 实例（覆盖默认自动构建流程）。
    pub fn with_cedar_authorizer(mut self, authorizer: Arc<CedarAuthorizer>) -> Self {
        self.custom_cedar = Some(authorizer);
        self
    }

    /// 直接注入自定义 [`Authorizer`] 实现（如测试双或自定义引擎）。
    pub fn with_authorizer(mut self, authorizer: Arc<dyn Authorizer>) -> Self {
        self.custom_authorizer = Some(authorizer);
        self
    }

    /// 在组合插件重建内嵌 `AuthPlugin` 的守卫配置时，保留已设置的 Cedar 授权引擎、策略、Schema、实体存储、审计与观察者扩展。
    #[cfg_attr(not(feature = "livecell-fly-seaorm"), allow(dead_code))]
    pub(crate) fn take_extensions_from(&mut self, prev: &mut Self) {
        self.observers.append(&mut prev.observers);
        self.schema_fragments.append(&mut prev.schema_fragments);
        self.inline_policies.append(&mut prev.inline_policies);
        if self.entity_store.is_none() {
            self.entity_store = prev.entity_store.take();
        }
        if self.authz_audit_sink.is_none() {
            self.authz_audit_sink = prev.authz_audit_sink.take();
        }
        if self.custom_cedar.is_none() {
            self.custom_cedar = prev.custom_cedar.take();
        }
        if self.custom_authorizer.is_none() {
            self.custom_authorizer = prev.custom_authorizer.take();
        }
        if self.sync_manifest.is_none() {
            self.sync_manifest = prev.sync_manifest.take();
        }
        #[cfg(any(
            feature = "auth-sql",
            all(feature = "auth", feature = "seaorm"),
            feature = "auth-oauth"
        ))]
        if self.table_prefix.is_none() {
            self.table_prefix = prev.table_prefix.take();
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        {
            self.audit_log = self.audit_log || prev.audit_log;
            if self.auth_tables.is_none() {
                self.auth_tables = prev.auth_tables.take();
            }
            if self.authz_tables.is_none() {
                self.authz_tables = prev.authz_tables.take();
            }
        }
        #[cfg(feature = "auth-oauth")]
        {
            if self.oauth_store.is_none() {
                self.oauth_store = prev.oauth_store.take();
            }
            if self.oauth_tables.is_none() {
                self.oauth_tables = prev.oauth_tables.take();
            }
        }
    }

    /// 为默认 guard 启用基于 HTTP-only 会话 Cookie 的有状态登录，详见 [`AuthGuard::with_sessions`]。
    #[cfg(feature = "auth-session")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-session")))]
    pub fn with_sessions(mut self) -> Self {
        self.default.sessions = true;
        self
    }

    /// 为默认 guard 声明未登录 HTML 页面导航的 302 登录页路径，详见 [`AuthGuard::with_login_page`]。
    pub fn with_login_page(mut self, login: impl Into<String>) -> Self {
        self.default = std::mem::take(&mut self.default).with_login_page(login);
        self
    }

    /// 为默认 guard 声明登录后禁止回跳的账户路由集合，详见 [`AuthGuard::with_account_routes`]。
    pub fn with_account_routes<I, S>(mut self, routes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.default = std::mem::take(&mut self.default).with_account_routes(routes);
        self
    }

    /// 注册全局认证事件观察者，按注册顺序接收全部 guard 产生的 [`crate::auth::AuthEvent`]。
    pub fn with_observer(mut self, observer: impl AuthObserver) -> Self {
        self.observers.push(Arc::new(observer));
        self
    }

    /// 将全部 guard 的认证事件写入 `SeaOrmPlugin` 数据库中的 `kxed_audit_log` 表（`kind = "auth"`）；该表须由应用迁移中的 `audit::history_migrations()` 先行创建。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self
    }

    /// 为 SQL 有状态认证表（`AuthTables`）、Cedar 授权表（`AuthzTables`）与 OAuth 绑定表（`OAuthTables`）统一设置表名前缀（如 `"app"` -> `app_auth_subjects` / `app_auth_records` / `app_auth_entities` / `app_auth_edges` / `app_auth_policies` / `app_oauth_identities`）。
    #[cfg(any(
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm"),
        feature = "auth-oauth"
    ))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "auth-sql",
            all(feature = "auth", feature = "seaorm"),
            feature = "auth-oauth"
        )))
    )]
    pub fn with_table_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.table_prefix = Some(prefix.into());
        self
    }

    /// 逐表覆写 SQL 有状态认证表名（优先级高于 [`Self::with_table_prefix`]）。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_auth_tables(mut self, tables: crate::auth::stateful::AuthTables) -> Self {
        self.auth_tables = Some(tables);
        self
    }

    /// 逐表覆写 SQL Cedar 授权表名（优先级高于 [`Self::with_table_prefix`]）。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_authz_tables(
        mut self,
        tables: crate::auth::engine::store_sql::AuthzTables,
    ) -> Self {
        self.authz_tables = Some(tables);
        self
    }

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

    /// 追加一套独立的用户身份体系守卫。
    pub fn guard(mut self, guard: AuthGuard) -> Self {
        self.guards.push(guard);
        self
    }

    /// 追加一套仅接受 Personal Access Token（Bearer）的独立守卫，强制禁用 Cookie 会话。
    pub fn with_pat_guard(mut self, mut guard: AuthGuard) -> Self {
        guard.token_only = true;
        self.guards.push(guard);
        self
    }

    /// 声明 Spoke 启动时上报给 Hub 的 [`crate::auth::AppAuthzManifest`]。
    pub fn with_sync_manifest(mut self, manifest: crate::auth::AppAuthzManifest) -> Self {
        self.sync_manifest = Some(manifest);
        self
    }

    /// 直接注入自定义 OAuth 外部身份绑定存储（启动时优先使用，跳过默认 SQL/内存存储创建）。
    #[cfg(feature = "auth-oauth")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
    pub fn with_oauth_store(
        mut self,
        store: Arc<dyn crate::auth::oauth::OAuthIdentityStore>,
    ) -> Self {
        self.oauth_store = Some(store);
        self
    }

    /// 指定 OAuth 外部身份绑定 SQL 表名配置（默认 `kxed_oauth_identities`，优先级高于 [`Self::with_table_prefix`]）。
    #[cfg(feature = "auth-oauth")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
    pub fn with_oauth_tables(mut self, tables: crate::auth::oauth::OAuthTables) -> Self {
        self.oauth_tables = Some(tables);
        self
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
        login_pages::resolve(config, declared, application.chain(plugins))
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
