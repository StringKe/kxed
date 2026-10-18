use crate::AuthConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{is_path_rule, GuardName};
use std::collections::{BTreeMap, BTreeSet};

/// 自己挂载登录页的 plugin 在 `declare` 里经 `PluginDeclaration::publish` 发布它，AuthPlugin 的预检与启动读出全部登记，
/// 与应用的 [`AuthGuard::with_login_page`](crate::AuthGuard::with_login_page) 同一语义，并把登录页按精确路径登记为匿名。
pub struct LoginPageRegistration {
    guard: Option<GuardName>,
    login: String,
    account_routes: Vec<String>,
}

impl LoginPageRegistration {
    /// `guard` 为 `None` 时是 `auth.default_guard`；每个 guard 至多一个登录页。
    pub fn new(guard: Option<GuardName>, login: impl Into<String>) -> Self {
        Self {
            guard,
            login: login.into(),
            account_routes: Vec::new(),
        }
    }

    /// 见 [`AuthGuard::with_account_routes`](crate::AuthGuard::with_account_routes)。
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

/// 一个 guard 的登录页与登录后不能回到的账户路由；登录页本身总在其中。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoginPage {
    pub(crate) login: String,
    pub(crate) account_routes: Vec<String>,
}

impl LoginPage {
    /// 回原页时排除的路由：登录页、登记的账户路由与它们段边界下的子路径。
    #[cfg(feature = "session")]
    pub(crate) fn excluded(&self) -> Vec<String> {
        let mut routes = vec![self.login.clone()];
        routes.extend(self.account_routes.iter().cloned());
        routes
    }
}

/// 应用与 plugin 登记的登录页按 guard 解析，`None` 解析成 `auth.default_guard`。预检与启动封存都经这里，
/// 同一份配置因此得到同一结论：不是路径规则、被 `auth.required_paths` 收紧、guard 未声明、同一 guard 两个登录页都是配置错误。
/// 同一登录页的几次登记合并各自的账户路由。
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

/// 登录页本身要求身份时每次打开都 302 回自己；登录页按精确路径匿名，只有同名的 `auth.required_paths` 能收紧它。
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
