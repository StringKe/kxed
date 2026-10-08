use super::FlyAccounts;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_plugin_auth::AuthConfig;

/// 未登录用户必须能打开的账户页面，其余账户页面自己按 session 判定。
const ENTRY_ACTIONS: [&str; 2] = ["login", "challenge"];

/// 账户前缀由 `build` 登记进 `AnonymousPaths`，这里核对显式配置没有把入口重新收紧；
/// 装了 AuthorizationPlugin 时它的公开路径不由认证规则推导，入口也必须在 `authorization.public_paths` 里。
pub(super) fn check(accounts: &FlyAccounts, probe: &ProcessLocalProbe) -> PluginResult {
    let auth = probe.config::<AuthConfig>()?;
    let base = accounts.base.as_ref();
    for action in ENTRY_ACTIONS {
        let path = accounts.path(action);
        if auth.requires_identity(&path, &[base]) != Some(false) {
            return Err(format!(
                "Fly account page {path} requires identity: remove the auth.required_paths entry that covers it"
            )
            .into());
        }
    }
    #[cfg(feature = "authz")]
    if probe.registered::<kxed_plugin_authz::AuthorizationPlugin>() {
        check_authorization(accounts, probe)?;
    }
    Ok(())
}

#[cfg(feature = "authz")]
fn check_authorization(accounts: &FlyAccounts, probe: &ProcessLocalProbe) -> PluginResult {
    let config = probe.config::<kxed_plugin_authz::AuthorizationConfig>()?;
    for action in ENTRY_ACTIONS {
        let path = accounts.path(action);
        if !config.is_public_path(&path) {
            return Err(format!(
                "Fly account page {path} is not public under AuthorizationPlugin: add {} to authorization.public_paths",
                accounts.base
            )
            .into());
        }
    }
    Ok(())
}
