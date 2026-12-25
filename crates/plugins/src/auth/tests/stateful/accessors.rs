use crate::auth::{
    AppCtxAuth, AuthGuard, AuthPlugin, AuthPrincipal, LoginOptions, MemoryAuthStore,
};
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
    assert!(
        ctx.password_verifier()
            .unwrap()
            .verify(SecretString::from("correct horse"), hash)
            .await
            .unwrap()
    );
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

/// 非请求上下文代码按配置读取缺省 `guard`，修改 `auth.default_guard` 配置后拼出的 `Uid` 随之变化。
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

/// 按名取 guard 的 `AuthSessions`：签发的认证记录属于这个 guard；未声明与没有存储的 guard 都是同一个缺登记的 500。
#[tokio::test]
async fn ctx_takes_the_sessions_of_a_named_guard() {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(MemoryAuthStore::new(16).unwrap(), super::accepting());
    let plugin = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), super::accepting())
        .guard(admin)
        .guard(AuthGuard::new("partner").unwrap());
    let mut running = super::harness().plugin(plugin).boot().await.unwrap();
    let ctx = running.app().clone();
    let sessions = ctx.auth_sessions_of("admin").unwrap();
    assert_eq!(sessions.guard().as_str(), "admin");
    let issued = sessions
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    assert!(!issued.token.expose_secret().is_empty());
    let default = ctx.auth_sessions().unwrap();
    let named = ctx.auth_sessions_of(default.guard()).unwrap();
    assert!(std::sync::Arc::ptr_eq(&default, &named));
    for guard in ["partner", "missing"] {
        let error = ctx.auth_sessions_of(guard).map(drop).unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("auth_store_not_registered"), "{guard}");
    }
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
        ctx.auth_sessions_of("admin").map(drop).unwrap_err(),
    ] {
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("state_not_registered"));
    }
    running.shutdown().await.unwrap();
}
