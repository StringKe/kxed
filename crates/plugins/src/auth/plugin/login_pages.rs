use crate::auth::AuthConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{is_path_rule, GuardName};
use std::collections::{BTreeMap, BTreeSet};

/// 自行挂载登录页的插件在 `Plugin::declare` 中通过 `PluginDeclaration::publish` 发布的登录页登记项，语义与 [`crate::auth::AuthGuard::with_login_page`] 一致并将登录页按精确路径开放匿名访问。
pub struct LoginPageRegistration {
    guard: Option<GuardName>,
    login: String,
    account_routes: Vec<String>,
}

impl LoginPageRegistration {
    /// 创建登录页登记项；`guard` 为 `None` 时指向 `auth.default_guard`，每个 guard 至多登记一个登录页。
    pub fn new(guard: Option<GuardName>, login: impl Into<String>) -> Self {
        Self {
            guard,
            login: login.into(),
            account_routes: Vec::new(),
        }
    }

    /// 附加登录后禁止回跳的账户路由，详见 [`crate::auth::AuthGuard::with_account_routes`]。
    pub fn with_account_routes<I, S>(mut self, routes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.account_routes
            .extend(routes.into_iter().map(Into::into));
        self
    }

    pub(super) fn parts(&self) -> (Option<&GuardName>, &str, &[String]) {
        (self.guard.as_ref(), &self.login, &self.account_routes)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoginPage {
    pub(crate) login: String,
    pub(crate) account_routes: Vec<String>,
}

impl LoginPage {
    #[cfg(feature = "auth-session")]
    pub(crate) fn excluded(&self) -> Vec<String> {
        let mut routes = vec![self.login.clone()];
        routes.extend(self.account_routes.iter().cloned());
        routes
    }
}

/// 合并校验应用与插件登记的登录页，确保预检与启动封存给出一致的配置诊断。
pub(super) fn resolve<'a>(
    config: &AuthConfig,
    declared: &BTreeSet<GuardName>,
    pages: impl IntoIterator<Item = (Option<&'a GuardName>, &'a str, &'a [String])>,
) -> PluginResult<BTreeMap<GuardName, LoginPage>> {
    let mut resolved = BTreeMap::<GuardName, LoginPage>::new();
    for (guard, login, account_routes) in pages {
        check_reachable(config, login)?;
        check_account_routes(login, account_routes)?;
        let guard = guard.unwrap_or(&config.default_guard);
        if !declared.contains(guard) {
            return Err(PluginError::config(format!(
                "login page {login} is registered for authentication guard {guard}, which is not declared"
            )));
        }
        let page = resolved.entry(guard.clone()).or_insert_with(|| LoginPage {
            login: login.to_owned(),
            account_routes: Vec::new(),
        });
        if page.login != login {
            return Err(PluginError::config(format!(
                "guard {guard} has two login pages: {} and {login}",
                page.login
            )));
        }
        for route in account_routes {
            if !page.account_routes.contains(route) {
                page.account_routes.push(route.clone());
            }
        }
    }
    Ok(resolved)
}

fn check_reachable(config: &AuthConfig, login: &str) -> PluginResult {
    if !is_path_rule(login) {
        return Err(PluginError::config(format!(
            "login page {login:?} is not a path rule accepted by kxed_core::is_path_rule"
        )));
    }
    if !config.required_paths.iter().any(|path| path == login) {
        return Ok(());
    }
    Err(PluginError::config(format!(
        "login page {login} must stay reachable without signing in: remove it from auth.required_paths"
    )))
}

fn check_account_routes(login: &str, routes: &[String]) -> PluginResult {
    match routes.iter().find(|route| !is_path_rule(route)) {
        Some(route) => Err(PluginError::config(format!(
            "account route {route:?} of login page {login} is not a path rule accepted by kxed_core::is_path_rule"
        ))),
        None => Ok(()),
    }
}
