use crate::{AppCtxAuth, AuthPlugin, AuthPrincipal, LoginOptions, MemoryAuthStore};
use kxed_core::{ExposeSecret, SecretString, StatusCode};

#[tokio::test]
async fn ctx_accessors_reach_the_installed_auth_services() {
    let mut running = super::harness()
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), super::accepting()))
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let hash = ctx
        .password_verifier()
        .unwrap()
        .hash(SecretString::from("correct horse"))
        .await
        .unwrap();
    assert!(ctx
        .password_verifier()
        .unwrap()
        .verify(SecretString::from("correct horse"), hash)
        .await
        .unwrap());
    let issued = ctx
        .auth_sessions()
        .unwrap()
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    assert!(!issued.token.expose_secret().is_empty());
    assert_eq!(ctx.default_guard().unwrap().as_str(), "user");
    running.shutdown().await.unwrap();
}

/// 不在请求里的代码按配置取缺省 guard，`auth.default_guard` 改名后拼出的 uid 跟着变。
#[tokio::test]
async fn the_default_guard_follows_the_configuration() {
    let mut running = super::harness()
        .config_override("auth.default_guard", "staff")
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), super::accepting()))
        .boot()
        .await
        .unwrap();
    let guard = running.app().default_guard().unwrap();
    assert_eq!(
        kxed_core::Uid::of(&guard, "42"),
        kxed_core::Uid::from("staff:42")
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn ctx_accessors_without_the_plugin_are_a_missing_state() {
    let mut running = super::harness().boot().await.unwrap();
    let ctx = running.app().clone();
    for error in [
        ctx.default_guard().map(drop).unwrap_err(),
        ctx.password_verifier().map(drop).unwrap_err(),
        ctx.auth_sessions().map(drop).unwrap_err(),
    ] {
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("state_not_registered"));
    }
    running.shutdown().await.unwrap();
}
