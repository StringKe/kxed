//! 只改配置的数据库 session：`SessionPlugin::new()` 加 `session.backend = "database"`，预检与 start 对
//! `SeaOrmPlugin` 的有无给出同一结论，`plugins_with` 注册的 plugin 也一样。
use crate::transport_limits::transport_config;
use kxed::config::ConfigLoader;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use serde_json::json;

const MISSING: &str = "session.backend = \"database\" requires SeaOrmPlugin";

fn without_database() -> ConfigLoader {
    transport_config(&[("session.backend", json!("database"))])
}

fn with_database() -> ConfigLoader {
    transport_config(&[
        ("session.backend", json!("database")),
        ("database.url", json!("sqlite::memory:")),
    ])
}

fn missing_direct() -> App {
    App::new()
        .config(without_database())
        .plugin(SessionPlugin::new())
}

fn missing_deferred() -> App {
    App::new()
        .config(without_database())
        .plugins_with(|_config| async { Ok((SessionPlugin::new(),)) })
}

fn present_direct() -> App {
    App::new()
        .config(with_database())
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new())
}

fn present_deferred() -> App {
    App::new()
        .config(with_database())
        .plugin(SessionPlugin::new())
        .plugins_with(|_config| async { Ok((SeaOrmPlugin::new(),)) })
}

#[tokio::test]
async fn the_database_backend_without_seaorm_fails_the_check_and_start_alike() {
    for (path, app) in [
        ("plugin", missing_direct as fn() -> App),
        ("plugins_with", missing_deferred),
    ] {
        let checked = app().check_config().errors.join("\n");
        assert!(checked.contains(MISSING), "{path}: {checked}");
        let started = app()
            .start()
            .await
            .err()
            .unwrap_or_else(|| panic!("{path}: start must fail"))
            .to_string();
        assert!(started.contains(MISSING), "{path}: {started}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_database_backend_with_seaorm_passes_the_check_and_start_alike() {
    for (path, app) in [
        ("plugin", present_direct as fn() -> App),
        ("plugins_with", present_deferred),
    ] {
        let report = app().check_config();
        assert!(report.errors.is_empty(), "{path}: {report}");
        let running = app()
            .start()
            .await
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        running.shutdown().await.unwrap();
    }
}
