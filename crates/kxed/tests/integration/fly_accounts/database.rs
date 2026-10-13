use super::service::Directory;
use kxed::config::ConfigLoader;
use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use serde_json::json;
use std::sync::Arc;

fn accounts() -> Arc<FlyAccounts> {
    Arc::new(FlyAccounts::new("/account", "/work", Arc::new(Directory::default())).unwrap())
}

/// 配置里写了 `session` 与 `auth` 段，读取它们的是 `FlyAccountPlugin::database` 内含的 Session 与 Auth。
fn config() -> ConfigLoader {
    sections()
        .with_override("database.url", json!("sqlite::memory:"))
        .unwrap()
}

fn sections() -> ConfigLoader {
    crate::transport_limits::transport_config(&[
        ("session.cookie.secure", json!(false)),
        ("auth.max_bearer_bytes", json!(4096)),
    ])
}

fn direct() -> App {
    with_config(config())
}

fn with_config(config: ConfigLoader) -> App {
    App::new()
        .config(config)
        .plugin(SeaOrmPlugin::new())
        .plugin(FlyAccountPlugin::database(accounts()))
        .plugin(LivecellPlugin::new())
}

async fn check_and_start_errors(app: impl Fn() -> App) -> (String, String) {
    let checked = app().check_config().errors.join("\n");
    let started = app()
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    (checked, started)
}

fn deferred() -> App {
    let accounts = accounts();
    App::new()
        .config(config())
        .plugin(LivecellPlugin::new())
        .plugins_with(move |_config| async move {
            Ok((SeaOrmPlugin::new(), FlyAccountPlugin::database(accounts)))
        })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_database_entry_reads_the_session_and_auth_sections_in_the_check_and_start() {
    for (path, build) in [
        ("plugin", direct as fn() -> App),
        ("plugins_with", deferred),
    ] {
        let report = build().check_config();
        assert!(report.errors.is_empty(), "{path}: {report}");
        let running = build()
            .start()
            .await
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        running.shutdown().await.unwrap();
    }
}

/// `plugins_with` 的闭包在预检里不执行，这条判定按类型做，推荐接线下预检与 start 同样拦下。
#[tokio::test]
async fn a_configured_session_backend_fails_the_check_and_start_alike() {
    let configured = || {
        config()
            .with_override("session.backend", json!("redis"))
            .unwrap()
    };
    for (path, app) in both_entries(configured) {
        let (checked, started) = check_and_start_errors(&app).await;
        for message in [checked, started] {
            assert!(
                message.contains("session.backend must be left unset or set to \"database\""),
                "{path}: {message}"
            );
        }
    }
}

type BuildApp = Box<dyn Fn() -> App>;

fn both_entries(configured: fn() -> ConfigLoader) -> [(&'static str, BuildApp); 2] {
    let deferred = move || {
        let accounts = accounts();
        App::new()
            .config(configured())
            .plugin(LivecellPlugin::new())
            .plugins_with(move |_config| async move {
                Ok((SeaOrmPlugin::new(), FlyAccountPlugin::database(accounts)))
            })
    };
    [
        (
            "plugin",
            Box::new(move || with_config(configured())) as BuildApp,
        ),
        ("plugins_with", Box::new(deferred)),
    ]
}

/// 账户路由自身的类型判定经组合 plugin 转发：`plugins_with` 下预检只跑类型判定，也与 start 同样拦下。
#[tokio::test]
async fn the_account_routes_type_check_is_forwarded_to_the_check_and_start() {
    let configured = || {
        config()
            .with_override("session.cookie.http_only", json!(false))
            .unwrap()
    };
    for (path, app) in both_entries(configured) {
        let (checked, started) = check_and_start_errors(&app).await;
        for message in [checked, started] {
            assert!(
                message.contains("HTTP-only session cookie with path=/"),
                "{path}: {message}"
            );
        }
    }
}

/// 内嵌 session 存进数据库，`SessionPlugin::new()` 的内存预算不适用：超出预算的 `session.memory` 不挡预检与启动。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_memory_session_budget_does_not_apply_to_the_database_entry() {
    let configured = || {
        config()
            .with_override("session.max_record_bytes", json!(1_048_576))
            .unwrap()
    };
    for (path, app) in both_entries(configured) {
        let report = app().check_config();
        assert!(report.errors.is_empty(), "{path}: {report}");
        let running = app()
            .start()
            .await
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        running.shutdown().await.unwrap();
    }
}

/// 只开 `livecell-fly-seaorm` 时 facade 不导出 `SeaOrmPlugin`，预检与 start 都写明要开的 feature。
#[tokio::test]
async fn the_database_entry_without_seaorm_names_the_facade_features_in_the_check_and_start() {
    let app = || {
        App::new()
            .config(sections())
            .plugin(FlyAccountPlugin::database(accounts()))
            .plugin(LivecellPlugin::new())
    };
    let (checked, started) = check_and_start_errors(app).await;
    for message in [checked, started] {
        assert!(message.contains("require SeaOrmPlugin"), "{message}");
        assert!(message.contains("`seaorm-*`"), "{message}");
    }
}

#[tokio::test]
async fn a_separate_auth_plugin_beside_the_database_entry_names_the_fix() {
    let (checked, started) = check_and_start_errors(|| direct().plugin(AuthPlugin::new())).await;
    for message in [checked, started] {
        assert!(message.contains("AuthCapability"), "{message}");
        assert!(
            message.contains("remove the separately registered"),
            "{message}"
        );
    }
}

#[tokio::test]
async fn a_separate_session_plugin_beside_the_database_entry_names_the_fix() {
    let (checked, started) = check_and_start_errors(|| direct().plugin(SessionPlugin::new())).await;
    for message in [checked, started] {
        assert!(message.contains("SessionCapability"), "{message}");
        assert!(
            message.contains("remove the separately registered"),
            "{message}"
        );
        assert!(
            message.contains("through an entry that does not include"),
            "{message}"
        );
    }
}

#[tokio::test]
async fn the_plain_entry_without_session_plugin_fails_the_check_and_start_alike() {
    let app = || {
        App::new()
            .config(crate::transport_limits::transport_config(&[]))
            .plugin(FlyAccountPlugin::new(accounts()))
            .plugin(LivecellPlugin::new())
    };
    let report = app().check_config();
    let checked = report.errors.join("\n");
    assert!(checked.contains("requires missing capability"), "{report}");
    let started = app()
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    assert!(started.contains("requires missing capability"), "{started}");
}
