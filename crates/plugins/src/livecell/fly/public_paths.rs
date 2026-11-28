use super::FlyAccounts;
use crate::auth::{AuthConfig, LoginPageRegistration};
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};

/// 账户所属 guard 的登录页 `{base}/login`，在 `declare` 里发布给 AuthPlugin，由它在预检与启动里用同一个判定核对并登记；`{base}` 下全部账户路由随之登记为不能回到的地址，认证层存原地址与 `take_intended` 都按它排除。
pub(super) fn login_page(accounts: &FlyAccounts) -> LoginPageRegistration {
    LoginPageRegistration::new(accounts.guard().cloned(), accounts.path("login"))
        .with_account_routes(accounts.account_routes())
}

/// 账户路由由 `build` 按精确路径登记进 `AnonymousPaths`，精确路径先于任何前缀生效，只有同名的 `auth.required_paths` 能收紧它，AuthPlugin 封存登记时拒绝这种配置，这里提前报出；登录页由 AuthPlugin 自己报出，这里不重复。
/// 装了 AuthorizationPlugin 时账户路由还要在 `authorization.public_paths` 里。
pub(super) fn check(accounts: &FlyAccounts, probe: &ProcessLocalProbe) -> PluginResult {
    let auth = probe.config::<AuthConfig>()?;
    let login = accounts.path("login");
    let routes: Vec<String> = accounts.route_paths().collect();
    let tightened = routes
        .iter()
        .find(|path| **path != login && auth.required_paths.contains(*path));
    if let Some(path) = tightened {
        return Err(format!(
            "Fly account page {path} requires identity: remove the auth.required_paths entry equal to it"
        )
        .into());
    }
    #[cfg(any(
        feature = "livecell-authz",
        all(feature = "livecell", feature = "authz")
    ))]
    if probe.is_registered::<crate::authz::AuthorizationPlugin>() {
        check_authorization(&routes, probe)?;
    }
    Ok(())
}

#[cfg(any(
    feature = "livecell-authz",
    all(feature = "livecell", feature = "authz")
))]
fn check_authorization(routes: &[String], probe: &ProcessLocalProbe) -> PluginResult {
    let config = probe.config::<crate::authz::AuthorizationConfig>()?;
    let missing: Vec<&str> = routes
        .iter()
        .filter(|path| !config.is_public_path(path))
        .map(String::as_str)
        .collect();
    match missing.first() {
        None => Ok(()),
        Some(first) => Err(format!(
            "Fly account page {first} is not public under AuthorizationPlugin: add {} to authorization.public_paths",
            missing.join(", ")
        )
        .into()),
    }
}
