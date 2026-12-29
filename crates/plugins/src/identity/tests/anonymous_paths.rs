//! `IdentityPlugin` 登记进 `AuthPlugin` 的匿名放行清单，与实际挂载的标准路由一致。

use super::fake_verifiers::{FakeOAuthVerifier, FakePasskeyVerifier};
use super::{shared_clock_guard, test_keyring};
use crate::auth::{AuthGuards, AuthPlugin};
use crate::identity::config::IdentityConfig;
use crate::identity::plugin::IdentityPlugin;
use kxed_core::http::Method;
use kxed_core::testing::PluginHarness;
use serde_json::json;
use std::sync::Arc;

/// 启动应用，返回登录、Passkey 登录、OAuth 回调三个端点各自是否匿名放行。
async fn anonymous(plugin: IdentityPlugin) -> [bool; 3] {
    let mut running = PluginHarness::new()
        .config_override("auth.default_policy", json!("required"))
        .plugin(AuthPlugin::new())
        .plugin(
            plugin
                .with_config(IdentityConfig::default())
                .with_keyring(test_keyring(b"kxed-identity-test-primary-key!!")),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.require_state::<AuthGuards>().unwrap();
    let allowed = [
        "/api/auth/login",
        "/api/auth/passkey/login",
        "/api/auth/oauth/google/callback",
    ]
    .map(|path| !guards.requires_identity_for_request(&Method::POST, path, path));
    running.shutdown().await.unwrap();
    allowed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_plugin_lets_anonymous_callers_reach_only_what_a_verifier_backs() {
    let _clock = shared_clock_guard().await;
    let plugin = IdentityPlugin::with_memory;
    assert_eq!(anonymous(plugin()).await, [true, false, false]);
    let oauth = plugin().with_oauth_verifier(Arc::new(FakeOAuthVerifier));
    assert_eq!(anonymous(oauth).await, [true, false, true]);
    let passkey = plugin().with_passkey_verifier(Arc::new(FakePasskeyVerifier));
    assert_eq!(anonymous(passkey).await, [true, true, false]);
    let unmounted = plugin()
        .with_oauth_verifier(Arc::new(FakeOAuthVerifier))
        .with_passkey_verifier(Arc::new(FakePasskeyVerifier))
        .without_routes();
    assert_eq!(anonymous(unmounted).await, [false; 3]);
}
