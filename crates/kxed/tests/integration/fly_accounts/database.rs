use super::service::Directory;
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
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
    App::new()
        .config(config())
        .plugin(SeaOrmPlugin::new())
        .plugin(FlyAccountPlugin::database(accounts()))
        .plugin(LivecellPlugin::new())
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

#[tokio::test]
async fn the_plain_entry_without_session_plugin_fails_the_check_and_start_alike() {
    let app = || {
        App::new()
            .config(sections())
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
