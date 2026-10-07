use super::config_check_tests::{runtime_with, start_outcome};
use crate::App;
use serde_json::json;

/// 预检之外的进程不受影响：出错原样交还调用方的 `?`，不退出进程。
#[test]
fn a_config_error_outside_the_check_is_returned_unchanged() {
    assert!(!crate::config_check_requested());
    assert_eq!(App::exit_on_config_error::<u8, String>(Ok(1)), Ok(1));
    assert_eq!(
        App::exit_on_config_error::<u8, String>(Err("database.url is missing".to_owned())),
        Err("database.url is missing".to_owned())
    );
}

/// 配置没能加载时报告里没有 environment 可报，只剩状态行与这条错误。
#[test]
fn a_report_for_an_unloaded_config_has_no_environment_line() {
    let report = crate::ConfigReport::failed(&"database.url is missing");
    assert_eq!(
        report.to_string(),
        "config check: FAIL\nerror: database.url is missing\n"
    );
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
            .runtime_config(runtime_with(&all))
            .plugin(SessionPlugin::new())
    };
    let report = app(&[]).check_config();
    assert!(report.is_ok(), "{report}");
    let expected = "256 MiB payload budget";
    let over = [("session.memory.max_capacity", json!(20_000))];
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
            .runtime_config(runtime_with(&overrides))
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
            ("cache.time_to_live", time_to_live),
        ];
        App::new()
            .runtime_config(runtime_with(&overrides))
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
