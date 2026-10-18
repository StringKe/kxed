use crate::AuthConfig;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{is_path_rule, GuardName};
use std::collections::{BTreeMap, BTreeSet};

/// 自己挂载登录页的 plugin 在 `declare` 里经 `PluginDeclaration::publish` 发布它，AuthPlugin 的预检与启动读出全部登记，
/// 与应用的 [`AuthGuard::with_login_page`](crate::AuthGuard::with_login_page) 同一语义，并把登录页按精确路径登记为匿名。
pub struct LoginPageRegistration {
    guard: Option<GuardName>,
    login: String,
}

impl LoginPageRegistration {
    /// `guard` 为 `None` 时是 `auth.default_guard`；每个 guard 至多一个登录页。
    pub fn new(guard: Option<GuardName>, login: impl Into<String>) -> Self {
        Self {
            guard,
            login: login.into(),
        }
    }

    pub(super) fn parts(&self) -> (Option<&GuardName>, &str) {
        (self.guard.as_ref(), &self.login)
    }
}

/// 应用与 plugin 登记的登录页按 guard 解析，`None` 解析成 `auth.default_guard`。预检与启动封存都经这里，
/// 同一份配置因此得到同一结论：不是路径规则、被 `auth.required_paths` 收紧、guard 未声明、同一 guard 两个登录页都是配置错误。
pub(super) fn resolve<'a>(
    config: &AuthConfig,
    declared: &BTreeSet<GuardName>,
    pages: impl IntoIterator<Item = (Option<&'a GuardName>, &'a str)>,
) -> PluginResult<BTreeMap<GuardName, String>> {
    let mut resolved = BTreeMap::new();
    for (guard, login) in pages {
        check_reachable(config, login)?;
        let guard = guard.unwrap_or(&config.default_guard);
        if !declared.contains(guard) {
            return Err(PluginError::config(format!(
                "login page {login} is registered for authentication guard {guard}, which is not declared"
            )));
        }
        match resolved.insert(guard.clone(), login.to_owned()) {
            Some(existing) if existing != login => {
                return Err(PluginError::config(format!(
                    "guard {guard} has two login pages: {existing} and {login}"
                )));
            }
            _ => {}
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
