use super::super::harness;
use super::plugin;
use crate::auth::AuthGuards;
use crate::session::SessionPlugin;
use kxed_core::GuardName;
use serde_json::json;

#[tokio::test]
async fn the_longest_guard_path_prefix_selects_the_primary_guard() {
    let mut running = harness()
        .config_override(
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}, {"prefix": "/admin/public", "guard": "user"}]),
        )
        .plugin(SessionPlugin::new())
        .plugin(plugin())
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    for (path, guard) in [
        ("/admin", "admin"),
        ("/admin/", "admin"),
        ("/admin/users/7", "admin"),
        ("/admin/public", "user"),
        ("/admin/public/login", "user"),
        ("/admin/publicity", "admin"),
        ("/administrator", "user"),
        ("/", "user"),
        ("/%61dmin/users", "admin"),
        ("/admin/%70ublic", "user"),
    ] {
        let resolved = guards.guard_for_path(path).map(GuardName::as_str);
        assert_eq!(resolved, Some(guard), "{path}");
    }
    for ambiguous in ["", "/%2e%2e/admin", "/admin%2fusers", "/admin/%zz"] {
        assert_eq!(guards.guard_for_path(ambiguous), None, "{ambiguous}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn configuration_that_names_an_undeclared_guard_fails_closed() {
    for (path, value) in [
        (
            "auth.guard_paths",
            json!([{"prefix": "/ops", "guard": "ops"}]),
        ),
        (
            "auth.guards",
            json!({"ops": {"stateful": {"max_sessions_per_subject": 2}}}),
        ),
        ("auth.jwt.guard", json!("ops")),
        ("auth.default_guard", json!("system")),
    ] {
        let booted = harness()
            .config_override(path, value)
            .plugin(SessionPlugin::new())
            .plugin(plugin())
            .boot()
            .await;
        if let Ok(mut running) = booted {
            running.shutdown().await.unwrap();
            panic!("{path} must fail closed");
        }
    }
}
