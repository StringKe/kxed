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
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn ctx_accessors_without_the_plugin_are_a_missing_state() {
    let mut running = super::harness().boot().await.unwrap();
    let ctx = running.app().clone();
    for error in [
        ctx.password_verifier().map(drop).unwrap_err(),
        ctx.auth_sessions().map(drop).unwrap_err(),
    ] {
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("state_not_registered"));
    }
    running.shutdown().await.unwrap();
}
