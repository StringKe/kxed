#![cfg(all(feature = "seaorm-sqlite", feature = "domain-events-sql"))]

use crate::domain_events::{DomainEventsPlugin, SqlDomainEventStore};
use crate::seaorm::{ConnectionLocality, SeaOrmPlugin, database_locality};
use kxed_core::plugin::{PluginRegistry, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use sea_orm::{ConnectOptions, Database, TransactionTrait};

fn multi_process_topology() -> ProcessTopology {
    ProcessTopology::multi_process()
}

fn build_probe(registry: &PluginRegistry, url: &str) -> ProcessLocalProbe {
    let repo = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .load()
        .unwrap();
    ProcessLocalProbe::new(repo, registry.config_reader_ids())
        .with_published(registry.published())
        .with_capabilities(registry.provided_capabilities())
}

fn check_surfaces_ok(registry: &PluginRegistry, url: &str) -> Result<(), String> {
    let probe = build_probe(registry, url);
    let topology = multi_process_topology();
    for res in registry.process_local_surfaces(&probe) {
        let uses = res.map_err(|err| err.to_string())?;
        topology
            .check_process_local(&uses)
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_db_busy_at_registration_recovers_after_release_for_check_and_boot() {
    let dir = tempfile::tempdir().unwrap();
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("early_release.db").display()
    );
    let mut opts = ConnectOptions::new(file_url.clone());
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();
    SqlDomainEventStore::migrate(&db).await.unwrap();

    // 注册插件时唯一连接被占用，首次预检前释放。
    let held = db.begin().await.unwrap();
    let mut registry = PluginRegistry::new();
    registry.register(SeaOrmPlugin::from_connection(db.clone()));
    registry.register(DomainEventsPlugin::new("orders"));
    held.rollback().await.unwrap();

    let probe = build_probe(&registry, &file_url);
    assert_eq!(
        database_locality(&probe).unwrap(),
        ConnectionLocality::Shared
    );
    check_surfaces_ok(&registry, &file_url).expect("released file db must pass preflight");

    let mut running = PluginHarness::new()
        .config_override("database.url", file_url)
        .topology(multi_process_topology())
        .register_all(registry)
        .boot()
        .await
        .expect("released file db must boot on same registered plugin instance");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_db_busy_at_first_check_fails_closed_then_recovers_after_release() {
    let dir = tempfile::tempdir().unwrap();
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("late_release.db").display()
    );
    let mut opts = ConnectOptions::new(file_url.clone());
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();
    SqlDomainEventStore::migrate(&db).await.unwrap();

    let held = db.begin().await.unwrap();
    let mut registry = PluginRegistry::new();
    registry.register(SeaOrmPlugin::from_connection(db.clone()));
    registry.register(DomainEventsPlugin::new("orders"));

    // 首次预检时仍占满：fail-closed 拒绝。
    let first_err = check_surfaces_ok(&registry, &file_url)
        .expect_err("busy file db must fail closed on first preflight");
    assert!(
        first_err.contains("unable to verify")
            && first_err.contains("fabric.allow_process_local = [\"domain_events\"]"),
        "{first_err}"
    );

    // 释放后同一注册实例重探恢复 Shared，预检与启动均通过。
    held.rollback().await.unwrap();
    check_surfaces_ok(&registry, &file_url).expect("released file db must pass second preflight");
    let mut running = PluginHarness::new()
        .config_override("database.url", file_url)
        .topology(multi_process_topology())
        .register_all(registry)
        .boot()
        .await
        .expect("released file db must boot after first preflight failed closed");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn encoded_memory_db_busy_at_registration_stays_blocked_before_and_after_release() {
    let url = "sqlite:%3Amemory%3A";
    let mut opts = ConnectOptions::new(url);
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();
    SqlDomainEventStore::migrate(&db).await.unwrap();

    let held = db.begin().await.unwrap();
    let mut registry = PluginRegistry::new();
    registry.register(SeaOrmPlugin::from_connection(db.clone()));
    registry.register(DomainEventsPlugin::new("orders"));

    // 占满时按 Indeterminate 拒绝。
    let busy_err =
        check_surfaces_ok(&registry, url).expect_err("busy encoded memory db must fail closed");
    assert!(busy_err.contains("unable to verify"), "{busy_err}");

    // 释放后重探确认 ProcessLocal，依然拒绝且启动失败。
    held.rollback().await.unwrap();
    let released_err = check_surfaces_ok(&registry, url)
        .expect_err("released encoded memory db must remain blocked");
    assert!(
        released_err.contains("domain_events: this process runs in multi-process"),
        "{released_err}"
    );

    let boot_err = PluginHarness::new()
        .config_override("database.url", url)
        .topology(multi_process_topology())
        .register_all(registry)
        .boot()
        .await
        .err()
        .expect("encoded memory db must never boot in multi-process mode")
        .to_string();
    assert!(
        boot_err.contains("domain_events: this process runs in multi-process"),
        "{boot_err}"
    );
    db.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_db_still_busy_at_boot_stays_rejected_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("still_busy.db").display()
    );
    let mut opts = ConnectOptions::new(file_url.clone());
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();
    SqlDomainEventStore::migrate(&db).await.unwrap();

    let held = db.begin().await.unwrap();
    let mut registry = PluginRegistry::new();
    registry.register(SeaOrmPlugin::from_connection(db.clone()));
    registry.register(DomainEventsPlugin::new("orders"));

    let boot_err = PluginHarness::new()
        .config_override("database.url", file_url)
        .topology(multi_process_topology())
        .register_all(registry)
        .boot()
        .await
        .err()
        .expect("continuously busy file db must fail closed on boot")
        .to_string();
    assert!(
        boot_err.contains("unable to verify")
            && boot_err.contains("fabric.allow_process_local = [\"domain_events\"]"),
        "{boot_err}"
    );
    held.rollback().await.unwrap();
    db.close().await.unwrap();
}
