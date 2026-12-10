use super::shell::derive_hub_account_base;
use crate::livecell::fly::FlySsoConfig;
use axum::http::{header::HOST, HeaderMap, HeaderValue};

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
