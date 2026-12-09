use super::service::Directory;
use super::sso::b64_key;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::Router;
use kxed_core::testing::PluginHarness;
use std::sync::Arc;

#[test]
fn allowed_redirect_hosts_supports_private_and_cidr_and_enforces_local_env_gate() {
    let private_sso = FlySsoConfig::enabled()
        .with_login_url("http://{host}:18000/account/login")
        .with_allowed_redirect_hosts(["private"]);

    // local 环境放行，非 local 环境硬拦截。
    assert!(private_sso.validate_for_environment("local").is_ok());
    for env in ["production", "staging"] {
        let err = private_sso
            .validate_for_environment(env)
            .unwrap_err()
            .to_string();
        assert!(err.contains("KXED_ENV=local"), "env={env} err={err}");
    }

    // "private" 覆盖 localhost、127.0.0.0/8、::1、RFC 1918 与 Tailscale CGNAT 100.64.0.0/10。
    for ok_url in [
        "http://localhost:18100/admin",
        "http://127.0.0.1:18100/admin",
        "http://127.10.20.30:18100/admin",
        "http://[::1]:18100/admin",
        "http://10.0.0.8:18100/admin",
        "http://172.16.5.9:18100/admin",
        "http://172.31.255.1:18100/admin",
        "http://192.168.22.206:18100/admin",
        "http://100.64.0.1:18100/admin",
        "http://100.127.255.254:18100/admin",
    ] {
        assert!(
            private_sso.validate_next(ok_url, &["/account"]).is_some(),
            "expected private match: {ok_url}"
        );
    }
    for denied_url in [
        "http://8.8.8.8:18100/admin",
        "http://100.63.255.255:18100/admin",
        "http://100.128.0.1:18100/admin",
        "http://172.15.0.1:18100/admin",
        "http://172.32.0.1:18100/admin",
        "https://evil.example.com/admin",
    ] {
        assert!(
            private_sso
                .validate_next(denied_url, &["/account"])
                .is_none(),
            "expected private reject: {denied_url}"
        );
    }

    // 显式 CIDR 匹配与非 local 环境硬拦截。
    let cidr_sso = FlySsoConfig::enabled().with_allowed_redirect_hosts([
        "192.168.0.0/16",
        "100.64.0.0/10",
        "fc00::/7",
    ]);
    assert!(cidr_sso.validate_for_environment("local").is_ok());
    assert!(cidr_sso.validate_for_environment("production").is_err());
    assert!(cidr_sso
        .validate_next("http://192.168.99.5:18100/admin", &["/account"])
        .is_some());
    assert!(cidr_sso
        .validate_next("http://100.90.1.2:18100/admin", &["/account"])
        .is_some());
    assert!(cidr_sso
        .validate_next("http://[fd12::1]:18100/admin", &["/account"])
        .is_some());
    assert!(cidr_sso
        .validate_next("http://192.169.0.1:18100/admin", &["/account"])
        .is_none());
    assert!(cidr_sso
        .validate_next("http://10.0.0.1:18100/admin", &["/account"])
        .is_none());

    // CSP form-action 自动跳过 private 与 CIDR，不输出非法指令。
    assert!(private_sso.form_action_origins().is_empty());
    assert!(cidr_sso.form_action_origins().is_empty());
}

#[tokio::test]
async fn non_local_environment_rejects_private_or_cidr_allowed_hosts_at_startup() {
    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", directory).unwrap());
    let sso = FlySsoConfig::enabled().with_allowed_redirect_hosts(["private"]);
    let app_key = b64_key(91);

    let err = PluginHarness::new()
        .environment("production")
        .config_override("app.slug", "hub")
        .config_override("app.key", app_key.as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.secure", false)
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts).with_sso(sso))
        .plugin(LivecellPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .err()
        .expect("production must reject private allowed_redirect_hosts")
        .to_string();
    assert!(err.contains("KXED_ENV=local"), "{err}");
}
