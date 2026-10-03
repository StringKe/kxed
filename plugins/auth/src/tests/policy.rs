use crate::{AuthGuards, AuthPlugin};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use serde_json::json;
use std::sync::Arc;

async fn boot_policy(default_policy: &str) -> (RunningPluginHarness, Arc<AuthGuards>) {
    let running = PluginHarness::new()
        .config_override("auth.default_policy", json!(default_policy))
        .config_override("auth.required_paths", json!(["/admin"]))
        .config_override("auth.anonymous_paths", json!(["/admin/login", "/public"]))
        .plugin(AuthPlugin::new())
        .boot()
        .await
        .expect("boot AuthPlugin");
    let guards = running.require_state::<AuthGuards>().unwrap();
    (running, guards)
}

/// 不经过 HTTP layer 的路径（Livecell 导航）按同一组规则判定是否要求身份。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requires_identity_follows_the_http_path_policy() {
    let (mut running, guards) = boot_policy("anonymous").await;
    for (path, expected) in [
        ("/", Some(false)),
        ("/desk", Some(false)),
        ("/admin", Some(true)),
        ("/admin/", Some(true)),
        ("/admin/users", Some(true)),
        ("/admin/login", Some(false)),
        ("/admin%2Fusers", None),
    ] {
        assert_eq!(guards.requires_identity(path), expected, "{path}");
    }
    running.shutdown().await.unwrap();

    let (mut running, guards) = boot_policy("required").await;
    for (path, expected) in [
        ("/desk", Some(true)),
        ("/public", Some(false)),
        ("/public/", Some(false)),
        ("/admin/login", Some(false)),
        ("/admin/users", Some(true)),
    ] {
        assert_eq!(guards.requires_identity(path), expected, "{path}");
    }
    running.shutdown().await.unwrap();
}
