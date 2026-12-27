//! K-006 返工回归测试：
//! 1. 五种框架 SQL 存储（DomainEvents、Identity、Webhook、Delivery、Ledger）绑定内存 SQLite（含多种 URL 写法）时在多进程下预检与启动均被拦截；
//! 2. 经由 `SeaOrmPlugin` 主库装配（`database.url = "sqlite::memory:"`）时同样被拦截；
//! 3. SQLite 文件库不禁，显式 `fabric.allow_process_local` 放行，真正单进程（`server.multi_process = false`）放行。

#![cfg(all(
    feature = "seaorm-sqlite",
    feature = "domain-events-sql",
    feature = "identity-sql",
    feature = "webhook-sql",
    feature = "delivery-sql",
    feature = "ledger-sql"
))]

use kxed::App;
use kxed::config::ConfigLoader;
use kxed::plugins::delivery::{DeliveryPlugin, SqlDeliveryStore};
use kxed::plugins::domain_events::{DomainEventsPlugin, SqlDomainEventStore};
use kxed::plugins::identity::{
    IdentityPlugin, IdentityTables, SqlIdentityStore, store::sql::IdentitySchemaOptions,
};
use kxed::plugins::ledger::{LedgerPlugin, SqlLedgerStore};
use kxed::plugins::seaorm::{
    SeaOrmPlugin,
    sea_orm::{ConnectOptions, Database},
};
use kxed::plugins::webhook::{SqlWebhookOutboxStore, WebhookPlugin};
use std::sync::Arc;

fn base_loader(dir: &tempfile::TempDir) -> ConfigLoader {
    let tasks_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("tasks.db").display()
    );
    ConfigLoader::testing()
        .with_override("tasks.storage.url", tasks_url)
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
}

#[tokio::test]
async fn sql_stores_bound_to_in_memory_sqlite_are_blocked_while_file_sqlite_is_allowed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let multi_loader = base_loader(&dir)
        .with_override("server.multi_process", true)
        .unwrap();
    let single_loader = base_loader(&dir)
        .with_override("server.multi_process", false)
        .unwrap();

    // 1) 多种内存 SQLite URL 写法在 SqlDomainEventStore 上均被拦，显式放行与单进程允许。
    for url in [
        "sqlite::memory:",
        "sqlite::memory:?cache=shared",
        "sqlite://?mode=memory",
        "sqlite:k006_multi?cache=shared&mode=memory",
    ] {
        let mut opts = ConnectOptions::new(url);
        opts.max_connections(1).min_connections(1);
        let db = Database::connect(opts).await.expect(url);
        SqlDomainEventStore::migrate(&db).await.expect("migrate");
        let store = Arc::new(SqlDomainEventStore::new(db));

        let report = App::new()
            .config(multi_loader.clone())
            .plugin(DomainEventsPlugin::new("orders").with_store(store.clone()))
            .check_config();
        assert!(
            !report.is_ok(),
            "{url}: injected SqlDomainEventStore on in-memory SQLite must fail config check"
        );
        assert!(
            report
                .errors
                .iter()
                .any(|err| err.contains("domain_events: this process runs in multi-process")),
            "{url}: {report}"
        );

        let start_err = App::new()
            .without_logging()
            .config(multi_loader.clone())
            .plugin(DomainEventsPlugin::new("orders").with_store(store.clone()))
            .start()
            .await
            .err()
            .expect("injected SqlDomainEventStore on in-memory SQLite must fail start")
            .to_string();
        assert!(
            start_err.contains("domain_events: this process runs in multi-process"),
            "{url}: {start_err}"
        );

        // 显式 allow_process_local 放行
        let allowed = multi_loader
            .clone()
            .with_override("fabric.allow_process_local", ["domain_events"])
            .unwrap();
        let running = App::new()
            .without_logging()
            .config(allowed)
            .plugin(DomainEventsPlugin::new("orders").with_store(store.clone()))
            .start()
            .await
            .expect("allow_process_local should allow in-memory sqlite SqlDomainEventStore");
        running.shutdown().await.expect("shutdown");

        // 真正单进程（server.multi_process = false）放行
        let single_running = App::new()
            .without_logging()
            .config(single_loader.clone())
            .plugin(DomainEventsPlugin::new("orders").with_store(store))
            .start()
            .await
            .expect("single-process should allow in-memory sqlite SqlDomainEventStore");
        single_running.shutdown().await.expect("shutdown");
    }

    // 2) 五种框架 SQL 存储绑定内存 SQLite 均走同一处检查并在预检和启动被拦。
    let mut mem_opts = ConnectOptions::new("sqlite::memory:");
    mem_opts.max_connections(1).min_connections(1);
    let mem_db = Database::connect(mem_opts).await.expect("connect mem");
    let id_store =
        SqlIdentityStore::new(mem_db.clone(), IdentityTables::with_prefix("kxed").unwrap());
    id_store
        .ensure_schema(&IdentitySchemaOptions::all())
        .await
        .expect("id schema");
    SqlWebhookOutboxStore::migrate(&mem_db)
        .await
        .expect("wh schema");
    let dl_store = SqlDeliveryStore::new(mem_db.clone());
    dl_store.ensure_schema().await.expect("dl schema");
    let lg_store = SqlLedgerStore::new(mem_db.clone()).expect("lg store");
    lg_store.ensure_schema().await.expect("lg schema");

    let id_report = App::new()
        .config(multi_loader.clone())
        .plugin(IdentityPlugin::with_store(Arc::new(id_store)))
        .check_config();
    assert!(!id_report.is_ok(), "in-memory SqlIdentityStore must fail");
    assert!(
        id_report
            .errors
            .iter()
            .any(|err| err.contains("identity: this process runs in multi-process")),
        "{id_report}"
    );

    let wh_report = App::new()
        .config(multi_loader.clone())
        .plugin(
            WebhookPlugin::new().with_store(Arc::new(SqlWebhookOutboxStore::new(mem_db.clone()))),
        )
        .check_config();
    assert!(
        !wh_report.is_ok(),
        "in-memory SqlWebhookOutboxStore must fail"
    );
    assert!(
        wh_report
            .errors
            .iter()
            .any(|err| err.contains("task_storage: this process runs in multi-process")),
        "{wh_report}"
    );

    let dl_report = App::new()
        .config(multi_loader.clone())
        .plugin(DeliveryPlugin::new().with_store(Arc::new(dl_store)))
        .check_config();
    assert!(!dl_report.is_ok(), "in-memory SqlDeliveryStore must fail");
    assert!(
        dl_report
            .errors
            .iter()
            .any(|err| err.contains("object_store: this process runs in multi-process")),
        "{dl_report}"
    );

    let lg_report = App::new()
        .config(multi_loader.clone())
        .plugin(LedgerPlugin::new().with_store(Arc::new(lg_store)))
        .check_config();
    assert!(!lg_report.is_ok(), "in-memory SqlLedgerStore must fail");
    assert!(
        lg_report
            .errors
            .iter()
            .any(|err| err.contains("ledger: this process runs in multi-process")),
        "{lg_report}"
    );

    // 3) 经由 SeaOrmPlugin 主库（database.url = sqlite::memory:）装配时同样拦截。
    let sea_mem_loader = multi_loader
        .clone()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap();
    let sea_de_report = App::new()
        .config(sea_mem_loader)
        .plugin(SeaOrmPlugin::new())
        .plugin(DomainEventsPlugin::new("orders"))
        .check_config();
    assert!(
        !sea_de_report.is_ok(),
        "DomainEventsPlugin via in-memory SeaOrmPlugin must fail"
    );
    assert!(
        sea_de_report
            .errors
            .iter()
            .any(|err| err.contains("domain_events: this process runs in multi-process")),
        "{sea_de_report}"
    );

    // 4) SQLite 文件库不禁：注入和 SeaOrmPlugin 装配都放行。
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("stores.db").display()
    );
    let mut file_opts = ConnectOptions::new(file_url);
    file_opts.max_connections(1).min_connections(1);
    let file_db = Database::connect(file_opts).await.expect("connect file db");
    SqlDomainEventStore::migrate(&file_db)
        .await
        .expect("migrate file db");
    let file_de = Arc::new(SqlDomainEventStore::new(file_db));
    let file_report = App::new()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(file_de.clone()))
        .check_config();
    assert!(
        file_report.is_ok(),
        "file-backed sqlite SqlDomainEventStore must be allowed: {file_report}"
    );
    let file_running = App::new()
        .without_logging()
        .config(multi_loader)
        .plugin(DomainEventsPlugin::new("orders").with_store(file_de))
        .start()
        .await
        .expect("file-backed sqlite SqlDomainEventStore must start");
    file_running.shutdown().await.expect("shutdown");
}
