use super::service::Directory;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountConfig, FlyAccountPlugin, FlyAccounts};
use crate::session::SessionPlugin;
use kxed_core::{
    plugin::{HttpStage, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun},
    testing::PluginHarness,
};
use std::sync::Arc;

fn accounts() -> Arc<FlyAccounts> {
    Arc::new(FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap())
}

fn auth(accounts: Arc<FlyAccounts>) -> AuthPlugin {
    AuthPlugin::new()
        .with_store(MemoryAuthStore::new(128).unwrap(), accounts)
        .with_sessions()
}

#[tokio::test]
async fn accounts_require_a_session_provider_and_http_only_root_cookie() {
    let missing = PluginHarness::new()
        .plugin(FlyAccountPlugin::new(accounts()))
        .boot()
        .await
        .err()
        .unwrap();
    assert!(missing.to_string().contains("SessionCapability"));
    for (key, value) in [
        ("session.cookie.http_only", serde_json::json!(false)),
        ("session.cookie.path", serde_json::json!("/account")),
    ] {
        let accounts = accounts();
        let result = PluginHarness::new()
            .config_override(key, value)
            .plugin(SessionPlugin::new())
            .plugin(auth(accounts.clone()))
            .plugin(FlyAccountPlugin::new(accounts))
            .boot()
            .await;
        assert!(
            result
                .err()
                .unwrap()
                .to_string()
                .contains("authentication requires")
        );
    }
    let accounts = accounts();
    let without_session_guard = PluginHarness::new()
        .config_override("session.cookie.path", "/account")
        .plugin(SessionPlugin::new())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(128).unwrap(), accounts.clone()))
        .plugin(FlyAccountPlugin::new(accounts))
        .boot()
        .await;
    assert!(
        without_session_guard
            .err()
            .unwrap()
            .to_string()
            .contains("authentication requires")
    );
}

#[tokio::test]
async fn account_configuration_has_defaults_precedence_and_bounded_credentials() {
    let first = accounts();
    let mut running = PluginHarness::new()
        .config_override("fly.accounts.challenge_lifetime", "60s")
        .config_override("fly.accounts.challenge_lifetime", "90s")
        .plugin(SessionPlugin::new())
        .plugin(auth(first.clone()))
        .plugin(FlyAccountPlugin::new(first))
        .boot()
        .await
        .unwrap();
    let config = running.config::<FlyAccountConfig>().unwrap();
    assert_eq!(
        config.challenge_lifetime,
        std::time::Duration::from_secs(90)
    );
    assert_eq!(config.max_form_bytes, 16384);
    assert_eq!(config.max_credential_bytes, 1024);
    running.shutdown().await.unwrap();
    let second = accounts();
    let result = PluginHarness::new()
        .config_override("fly.accounts.max_credential_bytes", 4096)
        .plugin(SessionPlugin::new())
        .plugin(auth(second.clone()))
        .plugin(FlyAccountPlugin::new(second))
        .boot()
        .await;
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("max_credential_bytes")
    );
    for (key, value) in [
        ("fly.accounts.challenge_seconds", serde_json::json!(300)),
        ("fly.accounts.challenge_lifetime", serde_json::json!("29s")),
        ("fly.accounts.challenge_lifetime", serde_json::json!("901s")),
    ] {
        let third = accounts();
        let message = PluginHarness::new()
            .config_override(key, value)
            .plugin(SessionPlugin::new())
            .plugin(auth(third.clone()))
            .plugin(FlyAccountPlugin::new(third))
            .boot()
            .await
            .err()
            .unwrap_or_else(|| panic!("{key} must fail closed"))
            .to_string();
        assert!(
            message.contains(key.trim_start_matches("fly.accounts.")),
            "{message}"
        );
    }
}

struct ConflictingAuthentication;

impl Plugin for ConflictingAuthentication {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<crate::auth::AuthCapability>();
        dependencies.require::<FlyAccountPlugin>();
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        context.http_transform(HttpStage::Authentication, |graphs| graphs)
    }
}

#[tokio::test]
async fn rollback_and_shutdown_release_account_state_for_a_new_application() {
    let accounts = accounts();
    let failed = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(auth(accounts.clone()))
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .plugin(ConflictingAuthentication)
        .boot()
        .await;
    assert!(failed.err().unwrap().to_string().contains("Authentication"));
    for _ in 0..2 {
        let mut running = PluginHarness::new()
            .plugin(SessionPlugin::new())
            .plugin(auth(accounts.clone()))
            .plugin(FlyAccountPlugin::new(accounts.clone()))
            .boot()
            .await
            .unwrap();
        assert!(running.state::<FlyAccounts>().is_some());
        running.shutdown().await.unwrap();
        assert!(
            accounts
                .is_session_valid(
                    &kxed_livecell::Viewer::authenticated("alice").with_auth_session("invalid")
                )
                .await
                .is_err()
        );
    }
}

#[test]
fn account_routes_cannot_escape_the_application_origin() {
    for base in [
        "//evil.test",
        "/",
        "/account?next=evil",
        "/account/../admin",
        "/account/{tenant}",
        "/account/%2e%2e/admin",
        "/account\tadmin",
    ] {
        assert!(FlyAccounts::new(base, "/admin", Arc::new(Directory::default())).is_err());
    }
    assert!(
        FlyAccounts::new(
            "/account",
            "https://evil.test",
            Arc::new(Directory::default())
        )
        .is_err()
    );
    for home in [
        "/t/prefix{tenant}",
        "/t/{tenant}/{tenant}",
        "/admin/%5cevil.test",
    ] {
        assert!(FlyAccounts::new("/account", home, Arc::new(Directory::default())).is_err());
    }
    assert!(
        FlyAccounts::new(
            "/account",
            "/t/{tenant}/admin",
            Arc::new(Directory::default())
        )
        .is_ok()
    );
}

#[test]
fn the_home_cannot_live_under_the_account_base() {
    for home in [
        "/account",
        "/account/",
        "/account/{tenant}",
        "/account/work",
    ] {
        let error = FlyAccounts::new("/account/", home, Arc::new(Directory::default()))
            .err()
            .unwrap_or_else(|| panic!("{home} is under the account base"));
        assert!(matches!(error, PluginError::Config(_)), "{home}: {error}");
        assert!(
            error.to_string().contains("account base"),
            "{home}: {error}"
        );
    }
    assert!(FlyAccounts::new("/account", "/accounts", Arc::new(Directory::default())).is_ok());
}

/// 账户路由按原样注册、跳转按原样写，浏览器请求的是编码形式，非 ASCII 的 base 或 home 永远进不去。
#[test]
fn account_paths_accept_only_ascii() {
    for (base, home) in [
        ("/账户", "/admin"),
        ("/account", "/后台"),
        ("/account", "/t/{tenant}/工作"),
    ] {
        let error = FlyAccounts::new(base, home, Arc::new(Directory::default()))
            .err()
            .unwrap_or_else(|| panic!("{base} {home} is not ASCII"));
        assert!(
            error.to_string().contains("must be ASCII"),
            "{base} {home}: {error}"
        );
    }
}
