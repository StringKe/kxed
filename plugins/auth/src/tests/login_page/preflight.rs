//! 登录页无论由应用登记还是由 plugin 在 `declare` 里发布，AuthPlugin 的预检与启动用同一个判定：被 `auth.required_paths` 收紧、
//! 不是路径规则、登记给未声明的 guard、同一 guard 两个不同的登录页时，`config check` 与启动给出同一个配置错误。

use super::{admin_with_login_page, harness, overrides, plugin, PluginLogin, ADMIN_LOGIN};
use crate::AuthPlugin;
use kxed_core::plugin::{Plugin, PluginRegistry, ProcessLocalProbe};
use kxed_core::ConfigLoader;

/// 与 host 的预检同样装入注册清单里发布的值，再取 AuthPlugin 的结论。
fn checked(required: &[&str], auth: AuthPlugin, login: Option<PluginLogin>) -> String {
    let loader = overrides(required)
        .into_iter()
        .fold(ConfigLoader::testing(), |loader, (key, value)| {
            loader.with_override(key, value).unwrap()
        });
    let mut registry = PluginRegistry::new();
    if let Some(login) = login {
        registry.register(login);
    }
    let probe = ProcessLocalProbe::new(loader.load().unwrap(), Vec::new())
        .with_published(registry.published());
    auth.check_config(&probe)
        .expect_err("the config check rejects it")
        .to_string()
}

/// 预检与启动都拒绝，且是同一条配置错误。
async fn rejected_alike(
    required: &[&str],
    expected: &str,
    auth: fn() -> AuthPlugin,
    login: Option<fn() -> PluginLogin>,
) {
    let checked = checked(required, auth(), login.map(|login| login()));
    assert!(checked.contains(expected), "{checked}");
    let harness = harness(required).plugin(auth());
    let harness = match login {
        Some(login) => harness.plugin(login()),
        None => harness,
    };
    let booted = harness.boot().await.err().expect("the boot rejects it");
    assert!(booted.is_configuration(), "{booted}");
    assert!(booted.to_string().contains(&checked), "{booted}");
}

const REACHABLE: &str = "must stay reachable without signing in";

#[tokio::test]
async fn an_application_login_page_in_required_paths_fails_the_check_and_the_boot_alike() {
    rejected_alike(&["/sign-in"], REACHABLE, plugin, None).await;
    rejected_alike(&["/admin/sign-in"], REACHABLE, admin_with_login_page, None).await;
}

#[tokio::test]
async fn a_published_login_page_in_required_paths_fails_the_check_and_the_boot_alike() {
    rejected_alike(&["/admin/sign-in"], REACHABLE, plugin, Some(|| ADMIN_LOGIN)).await;
}

#[tokio::test]
async fn a_published_login_page_that_is_not_a_path_rule_fails_the_check_and_the_boot_alike() {
    let logins: [fn() -> PluginLogin; 3] = [
        || PluginLogin {
            guard: None,
            login: "sign-in",
        },
        || PluginLogin {
            guard: None,
            login: "/sign-in?next=/",
        },
        || PluginLogin {
            guard: None,
            login: "/sign-in/",
        },
    ];
    for login in logins {
        rejected_alike(&[], "not a path rule", plugin, Some(login)).await;
    }
}

#[tokio::test]
async fn an_account_route_that_is_not_a_path_rule_fails_the_check_and_the_boot_alike() {
    let auth = || plugin().with_account_routes(["sign-out"]);
    rejected_alike(&[], "account route \"sign-out\"", auth, None).await;
}

#[tokio::test]
async fn a_login_page_for_an_undeclared_guard_fails_the_check_and_the_boot_alike() {
    let ops = || PluginLogin {
        guard: Some("ops"),
        login: "/ops/sign-in",
    };
    let undeclared = "guard ops, which is not declared";
    rejected_alike(&[], undeclared, plugin, Some(ops)).await;
}

/// `None` 解析成 `auth.default_guard`：应用登记的缺省 guard 登录页与 plugin 按显式名或 `None` 发布的另一页冲突。
#[tokio::test]
async fn two_login_pages_for_one_guard_fail_the_check_and_the_boot_alike() {
    let logins: [fn() -> PluginLogin; 2] = [
        || PluginLogin {
            guard: Some("user"),
            login: "/login",
        },
        || PluginLogin {
            guard: None,
            login: "/login",
        },
    ];
    for login in logins {
        rejected_alike(&[], "guard user has two login pages", plugin, Some(login)).await;
    }
}
