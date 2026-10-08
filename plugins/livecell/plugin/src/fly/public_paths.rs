use super::FlyAccounts;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_plugin_auth::AuthConfig;

/// 账户路由由 `build` 按精确路径登记进 `AnonymousPaths`，精确路径先于任何前缀生效，只有同名的 `auth.required_paths`
/// 能收紧它，AuthPlugin 封存登记时拒绝这种配置，这里提前报出；装了 AuthorizationPlugin 时账户路由还要在 `authorization.public_paths` 里。
pub(super) fn check(accounts: &FlyAccounts, probe: &ProcessLocalProbe) -> PluginResult {
    let auth = probe.config::<AuthConfig>()?;
    let routes: Vec<String> = accounts.route_paths().collect();
    for path in &routes {
        if auth.required_paths.contains(path) {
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
