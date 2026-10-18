//! 登录页无论由应用还是 plugin 登记，被 `auth.required_paths` 收紧时 `config check` 预检与启动给出同一个配置错误；
//! 登记给未声明的 guard、同一 guard 两个不同的登录页在启动时失败。

use super::{admin_with_login_page, harness, overrides, plugin, PluginLogin, ADMIN_LOGIN};
use crate::AuthPlugin;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::ConfigLoader;

const REACHABLE: &str = "must stay reachable without signing in";

fn probe(required: &[&str]) -> ProcessLocalProbe {
    let loader = overrides(required)
        .into_iter()
        .fold(ConfigLoader::testing(), |loader, (key, value)| {
            loader.with_override(key, value).unwrap()
        });
    ProcessLocalProbe::new(loader.load().unwrap(), Vec::new())
}

/// 预检与启动都拒绝，且是同一条配置错误。
async fn rejected_alike(
    required: &[&str],
    checked: kxed_core::plugin::PluginResult,
    auth: AuthPlugin,
    login: Option<PluginLogin>,
) {
    let checked = checked.expect_err("the config check rejects it");
    assert!(checked.to_string().contains(REACHABLE), "{checked}");
    let harness = harness(required).plugin(auth);
    let harness = match login {
        Some(login) => harness.plugin(login),
        None => harness,
    };
    let booted = harness.boot().await.err().expect("the boot rejects it");
    assert!(booted.is_configuration(), "{booted}");
    assert!(booted.to_string().contains(REACHABLE), "{booted}");
}

#[tokio::test]
async fn an_application_login_page_in_required_paths_fails_the_check_and_the_boot_alike() {
    let required = ["/sign-in"];
    let checked = plugin().check_config(&probe(&required));
    rejected_alike(&required, checked, plugin(), None).await;

    let required = ["/admin/sign-in"];
    let checked = admin_with_login_page().check_config(&probe(&required));
    rejected_alike(&required, checked, admin_with_login_page(), None).await;
}

/// plugin 在 `build` 里登记的登录页由它自己的 `check_config` 调 `AuthConfig::check_login_page` 预检，AuthPlugin 的预检看不到它。
#[tokio::test]
async fn a_plugin_login_page_in_required_paths_fails_the_check_and_the_boot_alike() {
    let required = ["/admin/sign-in"];
    assert!(plugin().check_config(&probe(&required)).is_ok());
    let checked = ADMIN_LOGIN.check_config(&probe(&required));
    rejected_alike(&required, checked, plugin(), Some(ADMIN_LOGIN)).await;
}

#[tokio::test]
async fn a_login_page_for_an_undeclared_guard_fails_the_boot() {
    let ops = PluginLogin {
        guard: Some("ops"),
        login: "/ops/sign-in",
    };
    let booted = harness(&[])
        .plugin(plugin())
        .plugin(ops)
        .boot()
        .await
        .err()
        .expect("an undeclared guard must fail");
    assert!(booted.is_configuration(), "{booted}");
    assert!(
        booted
            .to_string()
            .contains("guard ops, which is not declared"),
        "{booted}"
    );
}

/// `None` 在封存时才解析成 `auth.default_guard`：应用登记的缺省 guard 登录页与 plugin 按显式名登记的另一页在启动时冲突。
#[tokio::test]
async fn two_login_pages_for_the_default_guard_under_none_and_its_name_fail_the_boot() {
    let named = PluginLogin {
        guard: Some("user"),
        login: "/login",
    };
    let booted = harness(&[])
        .plugin(plugin())
        .plugin(named)
        .boot()
        .await
        .err()
        .expect("two login pages for one guard must fail");
    assert!(
        booted
            .to_string()
            .contains("guard user has two login pages"),
        "{booted}"
    );
}
