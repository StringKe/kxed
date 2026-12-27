//! 多进程下五类框架 SQL 存储与 SeaORM 主库绑定内存 SQLite 的拦截回归测试。
//! 覆盖多种内存 SQLite URL、文件 SQLite 放行、显式 `fabric.allow_process_local` 与单进程放行。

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn busy_single_connection_sqlite_blocks_in_memory_and_fails_closed_on_probe_timeout() {
    use kxed::plugins::seaorm::sea_orm::TransactionTrait as _;

    let dir = tempfile::tempdir().expect("tempdir");
    let multi_loader = base_loader(&dir)
        .with_override("server.multi_process", true)
        .unwrap();
    let allowed_loader = multi_loader
        .clone()
        .with_override("fabric.allow_process_local", ["domain_events"])
        .unwrap();

    // 1) 普通内存库：即使唯一连接被事务占满，连接选项也能直接识别并拦截，不等待探测超时。
    let mut plain_opts = ConnectOptions::new("sqlite::memory:");
    plain_opts.max_connections(1).min_connections(1);
    let plain_db = Database::connect(plain_opts).await.expect("plain mem");
    SqlDomainEventStore::migrate(&plain_db)
        .await
        .expect("migrate plain");
    let plain_tx = plain_db.begin().await.expect("hold sole plain connection");
    let plain_store = Arc::new(SqlDomainEventStore::new(plain_db.clone()));

    let plain_report = App::new()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(plain_store.clone()))
        .check_config();
    assert!(
        !plain_report.is_ok(),
        "busy plain sqlite::memory: must fail config check: {plain_report}"
    );
    assert!(
        plain_report
            .errors
            .iter()
            .any(|err| err.contains("fabric.allow_process_local = [\"domain_events\"]")),
        "plain busy report should hint allow_process_local: {plain_report}"
    );
    let plain_start = App::new()
        .without_logging()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(plain_store.clone()))
        .start()
        .await
        .err()
        .expect("busy plain sqlite::memory: must fail start")
        .to_string();
    assert!(
        plain_start.contains("fabric.allow_process_local = [\"domain_events\"]"),
        "plain busy start should hint allow_process_local: {plain_start}"
    );
    let plain_allowed = App::new()
        .without_logging()
        .config(allowed_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(plain_store))
        .start()
        .await
        .expect("explicit allow_process_local must allow busy plain sqlite::memory:");
    plain_tx.rollback().await.expect("release plain tx");
    plain_allowed.shutdown().await.expect("shutdown");
    plain_db.close().await.expect("close plain");

    // 2) 编码内存库：连接选项看不出，唯一连接被事务占满导致 pragma_database_list 探测超时，
    // 必须 fail-closed 报错说明无法确认并提示 fabric.allow_process_local，check 与 start 一致。
    let mut enc_opts = ConnectOptions::new("sqlite:%3Amemory%3A");
    enc_opts.max_connections(1).min_connections(1);
    let enc_db = Database::connect(enc_opts).await.expect("encoded mem");
    SqlDomainEventStore::migrate(&enc_db)
        .await
        .expect("migrate encoded");
    let enc_tx = enc_db.begin().await.expect("hold sole encoded connection");
    let enc_store = Arc::new(SqlDomainEventStore::new(enc_db.clone()));

    let enc_report = App::new()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(enc_store.clone()))
        .check_config();
    assert!(
        !enc_report.is_ok(),
        "busy encoded sqlite:%3Amemory%3A must fail config check: {enc_report}"
    );
    assert!(
        enc_report.errors.iter().any(|err| {
            err.contains("unable to verify")
                && err.contains("fabric.allow_process_local = [\"domain_events\"]")
        }),
        "busy encoded report must explain inability to verify and hint allow_process_local: {enc_report}"
    );
    let enc_start = App::new()
        .without_logging()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(enc_store.clone()))
        .start()
        .await
        .err()
        .expect("busy encoded sqlite:%3Amemory%3A must fail start")
        .to_string();
    assert!(
        enc_start.contains("unable to verify")
            && enc_start.contains("fabric.allow_process_local = [\"domain_events\"]"),
        "busy encoded start must explain inability to verify and hint allow_process_local: {enc_start}"
    );
    let enc_allowed_report = App::new()
        .config(allowed_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(enc_store.clone()))
        .check_config();
    assert!(
        enc_allowed_report.is_ok(),
        "allow_process_local must allow busy encoded check: {enc_allowed_report}"
    );
    let enc_allowed = App::new()
        .without_logging()
        .config(allowed_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(enc_store))
        .start()
        .await
        .expect("allow_process_local must allow busy encoded start");
    enc_tx.rollback().await.expect("release enc tx");
    enc_allowed.shutdown().await.expect("shutdown");
    enc_db.close().await.expect("close enc");

    // 3) 文件库：连接被占满无法确认时同样 fail-closed，释放后 check 与 start 都放行。
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("busy_file.db").display()
    );
    let mut file_opts = ConnectOptions::new(file_url);
    file_opts.max_connections(1).min_connections(1);
    let file_db = Database::connect(file_opts).await.expect("file db");
    SqlDomainEventStore::migrate(&file_db)
        .await
        .expect("migrate file");
    let file_tx = file_db.begin().await.expect("hold sole file connection");
    let file_store = Arc::new(SqlDomainEventStore::new(file_db.clone()));

    let busy_file_report = App::new()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(file_store.clone()))
        .check_config();
    assert!(
        !busy_file_report.is_ok(),
        "busy file sqlite with exhausted pool must fail closed: {busy_file_report}"
    );
    assert!(
        busy_file_report.errors.iter().any(|err| {
            err.contains("unable to verify")
                && err.contains("fabric.allow_process_local = [\"domain_events\"]")
        }),
        "{busy_file_report}"
    );
    file_tx.rollback().await.expect("release file tx");

    let idle_file_report = App::new()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(file_store.clone()))
        .check_config();
    assert!(idle_file_report.is_ok(), "{idle_file_report}");
    let idle_file_running = App::new()
        .without_logging()
        .config(multi_loader.clone())
        .plugin(DomainEventsPlugin::new("orders").with_store(file_store))
        .start()
        .await
        .expect("idle file sqlite must start");
    idle_file_running.shutdown().await.expect("shutdown");
    file_db.close().await.expect("close file");

    // 4) 共享 MySQL URL 经 SeaOrmPlugin 装配时，预检直接放行。
    #[cfg(feature = "seaorm-mysql")]
    {
        let mysql_loader = multi_loader
            .with_override("database.url", "mysql://root@127.0.0.1:3306/app")
            .unwrap();
        let mysql_report = App::new()
            .config(mysql_loader)
            .plugin(SeaOrmPlugin::new())
            .plugin(DomainEventsPlugin::new("orders"))
            .check_config();
        assert!(
            mysql_report.is_ok(),
            "shared MySQL URL must pass multi-process config check: {mysql_report}"
        );
    }
}
