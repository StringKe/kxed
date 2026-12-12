use super::shell::derive_hub_account_base;
use super::FlyAccounts;
use crate::livecell::fly::FlySsoConfig;
use axum::http::{header::HOST, HeaderMap, HeaderValue};

#[test]
fn tenant_login_home_only_overrides_login_for_the_named_tenant() {
    let mut accounts = FlyAccounts::deferred("/account", "/t/{tenant}/orders").unwrap();
    assert_eq!(accounts.login_home(Some("ops")), "/t/ops/orders");
    accounts
        .set_tenant_login_home("ops", "/t/ops/users")
        .unwrap();
    assert_eq!(accounts.login_home(Some("ops")), "/t/ops/users");
    assert_eq!(accounts.login_home(Some("acme")), "/t/acme/orders");
    assert_eq!(accounts.login_home(None), "/account/profile");
    assert_eq!(accounts.home(Some("ops")), "/t/ops/orders");
}

#[test]
fn tenant_login_home_rejects_unsafe_or_mismatched_paths() {
    let mut accounts = FlyAccounts::deferred("/account", "/t/{tenant}/orders").unwrap();
    for path in [
        "https://example.org/t/ops/users",
        "//example.org/t/ops/users",
        "/account/login",
        "/t/acme/users",
        "/t/ops/../acme/users",
        "/t/ops/%2e%2e/acme/users",
        "/t/ops/{tenant}",
        "/other/ops/users",
    ] {
        assert!(
            accounts.set_tenant_login_home("ops", path).is_err(),
            "{path}"
        );
    }
    assert!(accounts.set_tenant_login_home("", "/t//users").is_err());
    assert_eq!(accounts.login_home(Some("ops")), "/t/ops/orders");
    let mut plain = FlyAccounts::deferred("/account", "/orders").unwrap();
    assert!(plain.set_tenant_login_home("ops", "/t/ops/users").is_err());
}

#[test]
fn derives_hub_account_base_from_login_url() {
    assert_eq!(
        derive_hub_account_base("https://hub.example.com/account/login").as_deref(),
        Some("https://hub.example.com/account")
    );
    assert_eq!(
        derive_hub_account_base("http://127.0.0.1:18000/account/login?next=%2Fadmin").as_deref(),
        Some("http://127.0.0.1:18000/account")
    );
    assert_eq!(
        derive_hub_account_base("https://hub.example.com/auth/login/").as_deref(),
        Some("https://hub.example.com/auth")
    );
    assert_eq!(
        derive_hub_account_base("https://hub.example.com/login").as_deref(),
        Some("https://hub.example.com/account")
    );
    assert_eq!(derive_hub_account_base("   "), None);
}

#[test]
fn resolves_host_placeholder_and_expands_cross_site_return_to() {
    let sso = FlySsoConfig::enabled()
        .with_login_url("http://{host}:18000/account/login")
        .with_allowed_redirect_hosts(["127.0.0.1", "192.168.22.206"]);
    let mut headers = HeaderMap::new();
    headers.insert(HOST, HeaderValue::from_static("127.0.0.1:18040"));

    let resolved = sso
        .resolve_login_url(&headers, None)
        .expect("host placeholder resolves");
    assert_eq!(resolved, "http://127.0.0.1:18000/account/login");
    let hub_base = derive_hub_account_base(&resolved).expect("hub base derived");
    assert_eq!(hub_base, "http://127.0.0.1:18000/account");

    let expanded = sso.expand_next("/admin", &headers, None);
    assert_eq!(expanded, "http://127.0.0.1:18040/admin");
    assert_eq!(
        sso.validate_next(&expanded, &["/account"]).as_deref(),
        Some("http://127.0.0.1:18040/admin")
    );
    assert_eq!(
        sso.validate_next("https://evil.example/steal", &["/account"]),
        None
    );
}
