use super::super::config_check_tests::{runtime_with, start_outcome};
use crate::plugin::{Plugin, PluginCapability, PluginDeclaration};
use crate::App;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct Store;

impl PluginCapability for Store {}

struct StorePlugin;

impl Plugin for StorePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<Store>();
    }
}

struct StoreUser;

impl Plugin for StoreUser {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration
            .require_capability::<Store>()
            .require_capability::<kxed_runtime::event::EventCapability>();
    }
}

fn app() -> App {
    App::new().config(runtime_with(&[]))
}

/// 缺 capability、重复注册与和框架 plugin 重名都不连外部服务就能判定，预检与 start 报同一条；框架提供的 capability 不误报。
#[tokio::test]
async fn the_config_check_rejects_the_plugin_graph_start_rejects() {
    type Build = fn() -> App;
    let cases: [(&str, Build); 3] = [
        ("requires missing capability", || app().plugin(StoreUser)),
        ("duplicate plugin", || {
            app().plugin(StorePlugin).plugin(StorePlugin)
        }),
        ("duplicate plugin", || {
            app().plugin(kxed_runtime::event::EventPlugin::new())
        }),
    ];
    for (expected, build) in cases {
        let report = build().check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{expected}: {report}"
        );
        let started = start_outcome(build()).await.unwrap_err();
        assert!(started.contains(expected), "{expected}: {started}");
    }
    let complete = || app().plugin(StoreUser).plugin(StorePlugin);
    let report = complete().check_config();
    assert!(report.is_ok(), "{report}");
    start_outcome(complete())
        .await
        .expect("a complete graph starts");
}

/// 直接注册 session 认证却漏了 SessionPlugin：预检就以 FAIL 结束，不等启动时才报。
#[cfg(feature = "auth-session")]
#[tokio::test]
async fn session_authentication_without_a_session_plugin_fails_the_config_check() {
    use crate::plugins::auth::AuthPlugin;
    let build = || app().plugin(AuthPlugin::new().with_sessions());
    let expected = "requires missing capability";
    let report = build().check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(build()).await.unwrap_err();
    assert!(started.contains(expected), "{started}");
}

/// `plugins_with` 的闭包只在 start 执行；预检看不到它提供的 capability，不据此误报缺失，与直接注册重名时两边都报重复。
#[tokio::test]
async fn deferred_plugins_are_built_only_by_start() {
    let built = Arc::new(AtomicBool::new(false));
    let deferred = |built: Arc<AtomicBool>| {
        app()
            .plugin(StoreUser)
            .plugins_with(move |_config| async move {
                built.store(true, Ordering::SeqCst);
                Ok((StorePlugin,))
            })
    };
    let report = deferred(built.clone()).check_config();
    assert!(report.is_ok(), "{report}");
    assert!(!built.load(Ordering::SeqCst));
    start_outcome(deferred(built.clone()))
        .await
        .expect("the deferred provider satisfies the capability");
    assert!(built.load(Ordering::SeqCst));

    let unreachable = app().plugins_with(|_config| async {
        Err::<(StorePlugin,), _>("database is unreachable".into())
    });
    let started = start_outcome(unreachable).await.unwrap_err();
    assert!(started.contains("database is unreachable"), "{started}");

    let doubled = || {
        app()
            .plugin(StorePlugin)
            .plugins_with(|_config| async { Ok((StorePlugin,)) })
    };
    let report = doubled().check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("duplicate plugin")),
        "{report}"
    );
    let started = start_outcome(doubled()).await.unwrap_err();
    assert!(started.contains("duplicate plugin"), "{started}");
}
