use super::login_pages::{self, LoginPage, LoginPageRegistration};
use super::AuthPlugin;
use crate::auth::{AuthConfig, AuthGuard, AuthObserver, AuthSessionValidator, AuthStore};
use kxed_core::access::GuardAccess;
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

    /// 为默认 guard 配置角色与权限来源，详见 [`AuthGuard::with_access`]。
    pub fn with_access(mut self, access: impl GuardAccess) -> Self {
        self.default = std::mem::take(&mut self.default).with_access(access);
        self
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

    /// 判断当前插件实例是否显式启用了内置 SeaORM 密码账户表（`AuthPlugin::with_accounts`）。
    pub fn uses_builtin_accounts(&self) -> bool {
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        {
            self.default.uses_accounts()
        }
        #[cfg(not(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))]
        {
            false
        }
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

    #[cfg(any(
        feature = "auth-redis",
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm")
    ))]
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
