use super::FlyAccounts;
use crate::auth::{AuthConfig, LoginPageRegistration};
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};

/// 账户所属 guard 的登录页（内置 `{base}/login` 或外部 `login_url`），在 `declare` 里发布给 AuthPlugin；`{base}` 与登录页随之登记为不能回到的地址，认证层存原地址与 `take_intended` 都按它排除。
pub(super) fn login_page(accounts: &FlyAccounts) -> LoginPageRegistration {
    LoginPageRegistration::new(accounts.guard().cloned(), accounts.login_path())
        .with_account_routes(accounts.account_routes())
        .on_admin_hosts()
}

/// 账户路由由 `build` 按精确路径登记进 `AnonymousPaths`，精确路径先于任何前缀生效，只有同名的 `auth.required_paths` 能收紧它。
pub(super) fn check(accounts: &FlyAccounts, probe: &ProcessLocalProbe) -> PluginResult {
    let auth = probe.config::<AuthConfig>()?;
    let login = accounts.login_path();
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
    Ok(())
}
