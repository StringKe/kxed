use super::super::config_check_tests::{runtime_with, start_outcome};
use crate::App;
use crate::plugin::{Plugin, PluginResult, ProcessLocalProbe};
use serde_json::json;

#[derive(serde::Deserialize)]
struct TypeChecked {
    limit: u32,
}

impl kxed_core::ConfigSection for TypeChecked {
    const NAMESPACE: &'static str = "type_checked";

    fn defaults() -> serde_json::Value {
        json!({ "limit": 1 })
    }
}

struct TypeCheckedPlugin;

impl Plugin for TypeCheckedPlugin {
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        if probe.config::<TypeChecked>()?.limit > 8 {
            return Err("type_checked.limit must be at most 8".into());
        }
        Ok(())
    }
}

kxed_core::config_section!(TypeChecked, owners = [TypeCheckedPlugin]);

/// 类型级判定在只声明、只注册和两者都有时都由预检执行一次，与注册实例的 start 报同一条。
#[tokio::test]
async fn the_config_check_runs_type_level_checks_of_declared_plugins() {
    let expected = "type_checked.limit must be at most 8";
    let config = |limit: u32| runtime_with(&[("type_checked.limit", json!(limit))]);
    let declared = App::new()
        .config(config(1))
        .declare_plugin::<TypeCheckedPlugin>()
        .check_config();
    assert!(declared.is_ok(), "{declared}");
    let apps: [fn(App) -> App; 3] = [
        |app| app.declare_plugin::<TypeCheckedPlugin>(),
        |app| app.plugin(TypeCheckedPlugin),
        |app| {
            app.declare_plugin::<TypeCheckedPlugin>()
                .plugin(TypeCheckedPlugin)
        },
    ];
    for app in apps {
        let report = app(App::new().config(config(9))).check_config();
        let reported = report
            .errors
            .iter()
            .filter(|error| error.contains(expected));
        assert_eq!(reported.count(), 1, "{report}");
    }
    let started = start_outcome(App::new().config(config(9)).plugin(TypeCheckedPlugin));
    let started = started.await.unwrap_err();
    assert!(started.contains(expected), "{started}");
}

/// 文档写明集群内必须一致的框架键都进指纹；有声明默认值的键省略与显式写出默认值时指纹相同，取值不同时指纹不同。
#[test]
fn the_config_check_fingerprints_the_cluster_wide_framework_keys() {
    let fingerprints = |overrides: &[(&str, serde_json::Value)]| {
        App::new()
            .config(runtime_with(overrides))
            .check_config()
            .cluster_consistent
    };
    let omitted = fingerprints(&[]);
    for key in [
        "dispatch.timeout",
        "presence.single_connection",
        "presence.max_owner_routes",
    ] {
        assert!(omitted.iter().any(|(path, _)| path == key), "{key}");
    }
    let explicit = fingerprints(&[
        ("dispatch.timeout", json!("5s")),
        ("presence.single_connection", json!(false)),
        ("presence.max_owner_routes", json!(8192)),
    ]);
    assert_eq!(omitted, explicit);
    for (key, value) in [
        ("dispatch.timeout", json!("6s")),
        ("presence.max_owner_routes", json!(4096)),
    ] {
        assert_ne!(omitted, fingerprints(&[(key, value)]), "{key}");
    }
}

/// 两台进程的 cookie 密钥不同会让对方签发的 cookie 验签失败，指纹必须能比出来。
#[cfg(feature = "session")]
#[test]
fn the_config_check_fingerprints_the_session_cookie_key() {
    let key = |fill: &str| {
        let overrides = [
            ("session.cookie.protection.mode", json!("signed")),
            ("session.cookie.protection.key", json!(fill.repeat(88))),
        ];
        App::new()
            .config(runtime_with(&overrides))
            .check_config()
            .cluster_consistent
            .into_iter()
            .find(|(path, _)| path == "session.cookie.protection.key")
            .map(|(_, fingerprint)| fingerprint)
            .expect("session.cookie.protection.key is fingerprinted")
    };
    assert_eq!(key("A"), key("A"));
    assert_ne!(key("A"), key("B"));
}

/// Fly 推荐的接线只按类型声明全部 plugin，session cookie 的约束仍在预检里判定。
#[cfg(feature = "livecell-fly")]
#[test]
fn a_declared_fly_account_plugin_checks_the_session_cookie() {
    use crate::plugins::auth::AuthPlugin;
    use crate::plugins::livecell::{FlyAccountPlugin, LivecellPlugin};
    use crate::plugins::session::SessionPlugin;
    let expected = "HTTP-only session cookie with path=/";
    let reported = |key: &str, value: serde_json::Value| {
        App::new()
            .config(runtime_with(&[(key, value)]))
            .declare_plugin::<SessionPlugin>()
            .declare_plugin::<AuthPlugin>()
            .declare_plugin::<FlyAccountPlugin>()
            .declare_plugin::<LivecellPlugin>()
            .check_config()
            .errors
            .iter()
            .any(|error| error.contains(expected))
    };
    assert!(!reported("session.cookie.path", json!("/")));
    assert!(reported("session.cookie.path", json!("/account")));
    assert!(reported("session.cookie.http_only", json!(false)));
}

/// Fly 推荐接线：不连库的 LivecellPlugin 直接注册，连库的 plugin 放进 `plugins_with`。
/// 上传上限的实例级判定因此留在预检里，与 start 报同一条，预检也不执行闭包。
#[cfg(feature = "livecell")]
#[tokio::test]
async fn a_livecell_plugin_registered_beside_deferred_plugins_is_checked_by_the_config_check() {
    use crate::plugins::livecell::LivecellPlugin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let expected = "server.http.max_body_bytes is below the Livecell max_upload_bytes";
    let built = Arc::new(AtomicBool::new(false));
    let app = |built: Arc<AtomicBool>| {
        let overrides = [
            ("server.http.bind", json!("127.0.0.1:0")),
            ("server.http.max_body_bytes", json!(1024)),
        ];
        App::new()
            .config(runtime_with(&overrides))
            .plugin(LivecellPlugin::new())
            .plugins_with(move |_config| async move {
                built.store(true, Ordering::SeqCst);
                Ok((TypeCheckedPlugin,))
            })
    };
    let report = app(built.clone()).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    assert!(!built.load(Ordering::SeqCst));
    let started = start_outcome(app(built.clone())).await.unwrap_err();
    assert!(started.contains(expected), "{started}");
    assert!(built.load(Ordering::SeqCst));
}

/// 配置没能加载时报告里没有 environment 可报，状态行之后紧跟这条错误。
#[test]
fn a_report_for_an_unloaded_config_has_no_environment_line() {
    let root = tempfile::tempdir().expect("root");
    let loader = kxed_core::ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .config_dir("missing");
    let report = App::new().config(loader).check_config().to_string();
    let head = "config check: FAIL\nerror: selected config directory";
    assert!(report.starts_with(head), "{report}");
    assert!(!report.contains("environment:"), "{report}");
}

/// 选中 memory store 时的内存预算只看配置：预检与 start 报同一条，默认值本身通过。
#[cfg(feature = "session")]
#[tokio::test]
async fn the_config_check_rejects_a_session_memory_store_over_budget() {
    use crate::plugins::session::SessionPlugin;
    let app = |overrides: &[(&str, serde_json::Value)]| {
        let mut all = vec![("server.http.bind", json!("127.0.0.1:0"))];
        all.extend_from_slice(overrides);
        App::new()
            .config(runtime_with(&all))
            .plugin(SessionPlugin::new())
    };
    let report = app(&[]).check_config();
    assert!(report.is_ok(), "{report}");
    let expected = "256 MiB payload budget";
    let over = [("session.memory.max_entries", json!(20_000))];
    let report = app(&over).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(app(&over)).await.unwrap_err();
    assert!(started.contains(expected), "{started}");
}

/// session 认证的 cookie 约束与缺 AuthStore 只看配置与构造参数，预检与 start 报同一条。
#[cfg(feature = "auth-session")]
#[tokio::test]
async fn the_config_check_rejects_session_authentication_start_rejects() {
    use crate::plugins::auth::AuthPlugin;
    use crate::plugins::session::SessionPlugin;
    let app = |path: &str| {
        let overrides = [
            ("server.http.bind", json!("127.0.0.1:0")),
            ("session.cookie.path", json!(path)),
        ];
        App::new()
            .config(runtime_with(&overrides))
            .plugin(SessionPlugin::new())
            .plugin(AuthPlugin::new().with_sessions())
    };
    for (path, expected) in [
        ("/app", "HTTP-only session cookie with path=/"),
        ("/", "session authentication for guard"),
    ] {
        let report = app(path).check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{expected}: {report}"
        );
        let started = start_outcome(app(path)).await.unwrap_err();
        assert!(started.contains(expected), "{expected}: {started}");
    }
}

/// 选中共享 Redis 的 cache 必须有期限；预检只读配置与注册清单，不连 Redis。
#[cfg(feature = "cache-redis")]
#[test]
fn the_config_check_rejects_an_unbounded_redis_cache() {
    use crate::plugins::cache::CachePlugin;
    use crate::plugins::redis::RedisPlugin;
    let check = |time_to_live: serde_json::Value| {
        let overrides = [
            ("redis.url", json!("redis://127.0.0.1:9")),
            ("cache.backend", json!("redis")),
            ("cache.time_to_live", time_to_live),
        ];
        App::new()
            .config(runtime_with(&overrides))
            .plugin(RedisPlugin::new())
            .plugin(CachePlugin::new())
            .check_config()
    };
    let unbounded = check(json!(null));
    assert!(
        unbounded
            .errors
            .iter()
            .any(|error| error.contains("unbounded entries")),
        "{unbounded}"
    );
    let bounded = check(json!("5m"));
    assert!(
        !bounded.errors.iter().any(|error| error.contains("cache")),
        "{bounded}"
    );
}

#[cfg(feature = "session")]
#[test]
fn plaintext_http_with_secure_session_cookie_emits_an_actionable_hint() {
    use crate::plugins::session::SessionPlugin;
    let default_report = App::new()
        .config(runtime_with(&[]))
        .plugin(SessionPlugin::new())
        .check_config();
    assert!(
        default_report
            .hints
            .iter()
            .any(|hint| hint.contains("session.cookie.secure")
                && hint.contains("environments/local/")),
        "{default_report}"
    );

    let local_http = App::new()
        .config(runtime_with(&[("session.cookie.secure", json!(false))]))
        .plugin(SessionPlugin::new())
        .check_config();
    assert!(
        !local_http
            .hints
            .iter()
            .any(|hint| hint.contains("session.cookie.secure")),
        "{local_http}"
    );
}

/// Livecell 的 HTTP 命令与上传受 `command_timeout` 约束，外层 `server.http.handler_timeout` 更短时
/// 浏览器会先收到 504，而服务端命令可能已经提交；预检与 start 必须报同一条。
#[cfg(feature = "livecell")]
#[tokio::test]
async fn the_config_check_rejects_a_handler_timeout_below_the_livecell_command_bound() {
    use crate::plugins::livecell::{LivecellLimits, LivecellPlugin};
    use std::time::Duration;
    let expected = "is below the Livecell command response bound";
    let plugin = |command_timeout: Duration| {
        LivecellPlugin::with_limits(LivecellLimits {
            command_timeout,
            ..LivecellLimits::default()
        })
        .expect("limits")
    };
    let app = |overrides: &[(&str, serde_json::Value)], command_timeout: Duration| {
        let mut all = vec![("server.http.bind", json!("127.0.0.1:0"))];
        all.extend_from_slice(overrides);
        App::new()
            .config(runtime_with(&all))
            .plugin(plugin(command_timeout))
    };

    let too_long = [Duration::from_secs(120)];
    let report = app(&[], too_long[0]).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(app(&[], too_long[0])).await.unwrap_err();
    assert!(started.contains(expected), "{started}");

    let tight = [("server.http.handler_timeout", json!("20s"))];
    let report = app(&tight, Duration::from_secs(20)).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(app(&tight, Duration::from_secs(20)))
        .await
        .unwrap_err();
    assert!(started.contains(expected), "{started}");

    let exact = [("server.http.handler_timeout", json!("20100ms"))];
    assert!(app(&exact, Duration::from_secs(20)).check_config().is_ok());
    start_outcome(app(&exact, Duration::from_secs(20)))
        .await
        .expect("handler_timeout equal to the command bound starts");

    assert!(app(&[], Duration::from_secs(20)).check_config().is_ok());
    start_outcome(app(&[], Duration::from_secs(20)))
        .await
        .expect("default limits start under the default handler timeout");
}
