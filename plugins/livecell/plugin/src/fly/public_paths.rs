use super::FlyAccounts;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_plugin_auth::AuthConfig;

/// 账户路由由 `build` 登记进 `AnonymousPaths`，这里核对显式配置没有把它们重新收紧；
/// 装了 AuthorizationPlugin 时它的公开路径不由认证规则推导，账户路由也必须在 `authorization.public_paths` 里。
pub(super) fn check(accounts: &FlyAccounts, probe: &ProcessLocalProbe) -> PluginResult {
    let auth = probe.config::<AuthConfig>()?;
    let routes: Vec<String> = accounts.route_paths().collect();
    let registered: Vec<&str> = routes.iter().map(String::as_str).collect();
    for path in &routes {
        if auth.requires_identity(path, &registered) != Some(false) {
            return Err(format!(
                "Fly account page {path} requires identity: remove the auth.required_paths entry that covers it"
            )
            .into());
        }
    }
    #[cfg(feature = "authz")]
    if probe.registered::<kxed_plugin_authz::AuthorizationPlugin>() {
        check_authorization(&routes, probe)?;
    }
    Ok(())
}

#[cfg(feature = "authz")]
fn check_authorization(routes: &[String], probe: &ProcessLocalProbe) -> PluginResult {
    let config = probe.config::<kxed_plugin_authz::AuthorizationConfig>()?;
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
