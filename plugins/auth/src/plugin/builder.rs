use super::login_pages::{self, LoginPage, LoginPageRegistration};
use super::AuthPlugin;
use crate::{AuthConfig, AuthGuard, AuthObserver, AuthSessionValidator, AuthStore};
use kxed_core::access::GuardAccess;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_core::GuardName;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

impl AuthPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 见 [`AuthGuard::with_store`]：存储与账户 validator 一起声明。
    pub fn with_store(
        mut self,
        store: impl AuthStore,
        validator: impl AuthSessionValidator,
    ) -> Self {
        self.default = std::mem::take(&mut self.default).with_store(store, validator);
        self
    }

    /// 见 [`AuthGuard::with_database`]：认证记录存进 `SeaOrmPlugin` 连接的库，start 时建表。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn with_database(mut self, validator: impl AuthSessionValidator) -> Self {
        self.default = std::mem::take(&mut self.default).with_database(validator);
        self
    }

    /// 见 [`AuthGuard::with_access`]。
    pub fn with_access(mut self, access: impl GuardAccess) -> Self {
        self.default = std::mem::take(&mut self.default).with_access(access);
        self
    }

    #[cfg(feature = "session")]
    #[cfg_attr(docsrs, doc(cfg(feature = "session")))]
    pub fn with_sessions(mut self) -> Self {
        self.default.sessions = true;
        self
    }

    /// 见 [`AuthGuard::with_login_page`]：`auth.default_guard` 的登录页。
    pub fn with_login_page(mut self, login: impl Into<String>) -> Self {
        self.default = std::mem::take(&mut self.default).with_login_page(login);
        self
    }

    /// 见 [`AuthGuard::with_account_routes`]：`auth.default_guard` 登录后不能回到的账户路由。
    pub fn with_account_routes<I, S>(mut self, routes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.default = std::mem::take(&mut self.default).with_account_routes(routes);
        self
    }

    /// 登记认证事件的观察者，全部 guard 的事件都交给它；可登记多个，按登记顺序逐个调用。见 [`AuthObserver`]。
    pub fn with_observer(mut self, observer: impl AuthObserver) -> Self {
        self.observers.push(Arc::new(observer));
        self
    }

    /// 把全部 guard 的认证事件写进 `SeaOrmPlugin` 连接的库里的 `kxed_audit_log`（`kind = "auth"`），与 `#[audit(history)]` 同表；
    /// 表由应用 Migrator 里的 `audit::history_migrations()` 建，要求注册 `SeaOrmPlugin`。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self
    }

    pub fn guard(mut self, guard: AuthGuard) -> Self {
        self.guards.push(guard);
        self
    }

    /// 应用登记的观察者，`with_audit_log()` 时末尾加上写 `kxed_audit_log` 的那个；表读不到时启动失败，不在每次登录时写 warn。
    pub(super) async fn observers(
        &self,
        ctx: &kxed_core::plugin::PluginRun,
    ) -> PluginResult<Vec<crate::observer::SharedObserver>> {
        #[cfg(feature = "storage-sql")]
        if self.audit_log {
            let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
            let log = crate::audit_log::AuditLog::checked((*database).clone()).await?;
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
        #[cfg(feature = "session")]
        return std::iter::once(&self.default)
            .chain(&self.guards)
            .any(|guard| guard.sessions);
        #[cfg(not(feature = "session"))]
        false
    }

    #[cfg(feature = "storage-sql")]
    pub(super) fn uses_database(&self) -> bool {
        self.audit_log || self.uses_database_records()
    }

    #[cfg(feature = "storage-sql")]
    pub(super) fn uses_database_records(&self) -> bool {
        std::iter::once(&self.default)
            .chain(&self.guards)
            .any(AuthGuard::uses_database)
    }

    /// 应用经 builder 声明的登录页加上其他 plugin 发布的 [`LoginPageRegistration`]，按 guard 解析；预检与启动封存都调它。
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

    /// 按配置补全默认 guard 的名字，并拒绝重复或配置里引用了却没有声明的 guard。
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
