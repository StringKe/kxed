//! 多进程拓扑守卫的回归测试：
//! - 生产环境 `server.role = "all"` 且无 Fabric 组网时，未显式声明 `server.multi_process` 在预检和启动期都报错并附填写指引；开发/测试环境不变；
//! - 显式注入的内存/本机存储后端（`DomainEventsPlugin`、`IdentityPlugin`、`WebhookPlugin`、`DeliveryPlugin`、`LedgerPlugin` 等）在多进程拓扑下同样受 `ProcessTopology` 本地数据面守卫拦截。

use kxed::App;
use kxed::config::ConfigLoader;
use kxed::plugin::{Plugin, PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::sync::{Arc, Mutex};

struct SurfaceProbePlugin {
    surface: Option<ProcessLocalSurface>,
    reason: &'static str,
    observed: Arc<Mutex<Option<(bool, bool)>>>,
}

impl SurfaceProbePlugin {
    fn new(
        surface: Option<ProcessLocalSurface>,
        reason: &'static str,
        observed: Arc<Mutex<Option<(bool, bool)>>>,
    ) -> Self {
        Self {
            surface,
            reason,
            observed,
        }
    }
}

impl Plugin for SurfaceProbePlugin {
    fn process_local_surfaces(
        &self,
        _probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Ok(self
            .surface
            .map(|surface| vec![ProcessLocalUse::new(surface, self.reason)])
            .unwrap_or_default())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let topology = ctx.require_state::<ProcessTopology>()?;
        *self.observed.lock().unwrap() =
            Some((topology.is_clustered(), topology.is_multi_process()));
        Ok(())
    }
}

fn shared_sqlite_url(dir: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("tasks.db").display()
    )
}

fn base_loader(dir: &tempfile::TempDir) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("tasks.storage.url", shared_sqlite_url(dir))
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
async fn production_all_without_fabric_requires_explicit_multi_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let prod_loader = base_loader(&dir).environment("production").unwrap();

    // 生产环境 role = all 且无 Fabric 组网时，未显式声明 server.multi_process 必须在预检和启动都报错
    let report = App::new().config(prod_loader.clone()).check_config();
    assert!(
        !report.is_ok(),
        "production all without server.multi_process must fail config check"
    );
    let joined = report.errors.join("\n");
    assert!(
        joined.contains("server.multi_process")
            && joined.contains("true")
            && joined.contains("false"),
        "error should explain how to set server.multi_process: {joined}"
    );

    let start_err = App::new()
        .without_logging()
        .config(prod_loader.clone())
        .start()
        .await
        .err()
        .expect("production all without server.multi_process must fail start")
        .to_string();
    assert!(
        start_err.contains("server.multi_process")
            && start_err.contains("true")
            && start_err.contains("false"),
        "start error should explain how to set server.multi_process: {start_err}"
    );

    // 显式 server.multi_process = false：单实例放行（含进程内表面）
    let explicit_false = prod_loader
        .clone()
        .with_override("server.multi_process", false)
        .unwrap();
    let observed = Arc::new(Mutex::new(None));
    let ok_report = App::new()
        .config(explicit_false.clone())
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::Cache),
            "cache is per process",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(ok_report.is_ok(), "{ok_report}");
    let running = App::new()
        .without_logging()
        .config(explicit_false)
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::Cache),
            "cache is per process",
            Arc::clone(&observed),
        ))
        .start()
        .await
        .expect("explicit server.multi_process = false should start");
    assert_eq!(*observed.lock().unwrap(), Some((false, false)));
    running.shutdown().await.expect("shutdown");

    // 显式 server.multi_process = true：触发多进程 fail-closed 守卫
    let explicit_true = prod_loader
        .clone()
        .with_override("server.multi_process", true)
        .unwrap();
    let blocked_report = App::new()
        .config(explicit_true)
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::Cache),
            "cache is per process",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(!blocked_report.is_ok(), "{blocked_report}");
    assert!(
        blocked_report.errors.iter().any(|err| {
            err.contains("cache: this process runs in multi-process or split-role mode")
        }),
        "{blocked_report}"
    );

    // 生产环境拆分角色（web/worker）或 Fabric 组网不要求再写 server.multi_process
    for role in ["web", "worker"] {
        let role_loader = prod_loader
            .clone()
            .with_override("server.role", role)
            .unwrap();
        let role_report = App::new().config(role_loader).check_config();
        assert!(role_report.is_ok(), "role={role}: {role_report}");
    }
    let clustered_loader = prod_loader
        .clone()
        .with_override("fabric.seeds", ["127.0.0.1:9"])
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap();
    let clustered_report = App::new().config(clustered_loader).check_config();
    assert!(clustered_report.is_ok(), "{clustered_report}");

    // 开发（local）和测试（test）环境保持默认行为不变
    for env in ["local", "test"] {
        let dev_loader = base_loader(&dir).environment(env).unwrap();
        let dev_report = App::new().config(dev_loader).check_config();
        assert!(dev_report.is_ok(), "env={env}: {dev_report}");
    }

    // prod 简称同样视为生产环境
    let prod_short = base_loader(&dir).environment("prod").unwrap();
    let prod_short_report = App::new().config(prod_short).check_config();
    assert!(
        !prod_short_report.is_ok()
            && prod_short_report
                .errors
                .iter()
                .any(|err| err.contains("server.multi_process")),
        "prod env must require explicit server.multi_process: {prod_short_report}"
    );

    // TOML 文件与环境变量入口都能显式声明 server.multi_process
    let toml_dir = tempfile::tempdir().expect("tempdir");
    let env_dir = toml_dir.path().join("config/environments/production");
    std::fs::create_dir_all(&env_dir).unwrap();
    std::fs::write(
        env_dir.join("server.toml"),
        "multi_process = false\n[http]\nbind = \"127.0.0.1:0\"\n",
    )
    .unwrap();
    let toml_loader = ConfigLoader::new()
        .root(toml_dir.path())
        .read_process_environment(false)
        .environment("production")
        .unwrap()
        .with_override("tasks.storage.url", shared_sqlite_url(&toml_dir))
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap();
    let toml_report = App::new().config(toml_loader).check_config();
    assert!(
        toml_report.is_ok(),
        "TOML multi_process = false: {toml_report}"
    );

    let env_file_dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        env_file_dir.path().join(".env.production"),
        "KXED__SERVER__MULTI_PROCESS=false\nKXED__SERVER__HTTP__BIND=127.0.0.1:0\n",
    )
    .unwrap();
    let env_file_loader = ConfigLoader::new()
        .root(env_file_dir.path())
        .read_process_environment(false)
        .environment("production")
        .unwrap()
        .with_override("tasks.storage.url", shared_sqlite_url(&env_file_dir))
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap();
    let env_file_report = App::new().config(env_file_loader).check_config();
    assert!(
        env_file_report.is_ok(),
        "KXED__SERVER__MULTI_PROCESS=false: {env_file_report}"
    );
}

#[cfg(feature = "domain-events")]
#[tokio::test]
async fn injected_memory_domain_events_store_is_blocked_in_multi_process() {
    use kxed::plugins::domain_events::{DomainEventsPlugin, MemoryDomainEventStore};

    for (key, value) in [
        ("server.multi_process", serde_json::json!(true)),
        ("server.role", serde_json::json!("web")),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let loader = base_loader(&dir).with_override(key, value).unwrap();

        let report = App::new()
            .config(loader.clone())
            .plugin(
                DomainEventsPlugin::new("orders")
                    .with_store(Arc::new(MemoryDomainEventStore::new())),
            )
            .check_config();
        assert!(
            !report.is_ok(),
            "{key}: injected MemoryDomainEventStore must fail config check"
        );
        assert!(
            report.errors.iter().any(|err| {
                err.contains("domain_events: this process runs in multi-process or split-role mode")
                    && err.contains("fabric.allow_process_local = [\"domain_events\"]")
            }),
            "{key}: {report}"
        );

        let start_err = App::new()
            .without_logging()
            .config(loader.clone())
            .plugin(
                DomainEventsPlugin::new("orders")
                    .with_store(Arc::new(MemoryDomainEventStore::new())),
            )
            .start()
            .await
            .err()
            .expect("injected MemoryDomainEventStore must fail start")
            .to_string();
        assert!(
            start_err
                .contains("domain_events: this process runs in multi-process or split-role mode"),
            "{key}: {start_err}"
        );

        let allowed = loader
            .with_override("fabric.allow_process_local", ["domain_events"])
            .unwrap();
        let running = App::new()
            .without_logging()
            .config(allowed)
            .plugin(
                DomainEventsPlugin::new("orders")
                    .with_store(Arc::new(MemoryDomainEventStore::new())),
            )
            .start()
            .await
            .expect("acknowledged injected MemoryDomainEventStore should start");
        running.shutdown().await.expect("shutdown");
    }
}

#[cfg(all(
    feature = "identity",
    feature = "webhook",
    feature = "delivery",
    feature = "ledger"
))]
#[tokio::test]
async fn injected_memory_stores_across_plugins_are_blocked_in_multi_process() {
    use kxed::plugins::delivery::{DeliveryPlugin, MemoryDeliveryStore};
    use kxed::plugins::identity::{IdentityPlugin, MemoryIdentityStore};
    use kxed::plugins::ledger::{LedgerPlugin, MemoryLedgerStore};
    use kxed::plugins::webhook::{MemoryWebhookOutboxStore, WebhookPlugin};

    let dir = tempfile::tempdir().expect("tempdir");
    let loader = base_loader(&dir)
        .with_override("server.multi_process", true)
        .unwrap();

    // IdentityPlugin::with_store(MemoryIdentityStore)
    let id_report = App::new()
        .config(loader.clone())
        .plugin(IdentityPlugin::with_store(Arc::new(
            MemoryIdentityStore::new(),
        )))
        .check_config();
    assert!(!id_report.is_ok(), "injected MemoryIdentityStore must fail");
    assert!(
        id_report
            .errors
            .iter()
            .any(|err| err.contains("identity: this process runs in multi-process")),
        "{id_report}"
    );

    // WebhookPlugin::with_store(MemoryWebhookOutboxStore)
    let wh_report = App::new()
        .config(loader.clone())
        .plugin(WebhookPlugin::new().with_store(Arc::new(MemoryWebhookOutboxStore::new())))
        .check_config();
    assert!(
        !wh_report.is_ok(),
        "injected MemoryWebhookOutboxStore must fail"
    );
    assert!(
        wh_report
            .errors
            .iter()
            .any(|err| err.contains("task_storage: this process runs in multi-process")),
        "{wh_report}"
    );

    // DeliveryPlugin::with_store(MemoryDeliveryStore)
    let dl_report = App::new()
        .config(loader.clone())
        .plugin(DeliveryPlugin::new().with_store(Arc::new(MemoryDeliveryStore::new())))
        .check_config();
    assert!(!dl_report.is_ok(), "injected MemoryDeliveryStore must fail");
    assert!(
        dl_report
            .errors
            .iter()
            .any(|err| err.contains("object_store: this process runs in multi-process")),
        "{dl_report}"
    );

    // LedgerPlugin::with_store(MemoryLedgerStore)
    let lg_report = App::new()
        .config(loader)
        .plugin(LedgerPlugin::new().with_store(Arc::new(MemoryLedgerStore::new())))
        .check_config();
    assert!(!lg_report.is_ok(), "injected MemoryLedgerStore must fail");
    assert!(
        lg_report
            .errors
            .iter()
            .any(|err| err.contains("ledger: this process runs in multi-process")),
        "{lg_report}"
    );
}

#[cfg(all(
    feature = "seaorm-sqlite",
    feature = "domain-events-sql",
    feature = "identity-sql",
    feature = "webhook-sql",
    feature = "delivery-sql",
    feature = "ledger-sql"
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn encoded_in_memory_sqlite_is_blocked_across_injected_sql_stores_and_seaorm() {
    use kxed::plugins::delivery::{DeliveryPlugin, SqlDeliveryStore};
    use kxed::plugins::domain_events::{DomainEventsPlugin, SqlDomainEventStore};
    use kxed::plugins::identity::{IdentityPlugin, IdentityTables, SqlIdentityStore};
    use kxed::plugins::ledger::{LedgerPlugin, SqlLedgerStore};
    use kxed::plugins::seaorm::{
        SeaOrmPlugin,
        sea_orm::{ConnectOptions, Database},
    };
    use kxed::plugins::webhook::{SqlWebhookOutboxStore, WebhookPlugin};

    let dir = tempfile::tempdir().expect("tempdir");
    let loader = base_loader(&dir)
        .with_override("server.multi_process", true)
        .unwrap();

    for url in ["sqlite:%3Amemory%3A", "sqlite://%3Amemory%3A"] {
        let mut opts = ConnectOptions::new(url);
        opts.max_connections(1).min_connections(1);
        let db = Database::connect(opts).await.expect(url);

        let id_app =
            App::new()
                .without_logging()
                .config(loader.clone())
                .plugin(IdentityPlugin::with_store(Arc::new(SqlIdentityStore::new(
                    db.clone(),
                    IdentityTables::with_prefix("kxed").unwrap(),
                ))));
        assert!(!id_app.check_config().is_ok(), "identity {url}");
        assert!(id_app.start().await.is_err(), "identity start {url}");

        let wh_app = App::new().without_logging().config(loader.clone()).plugin(
            WebhookPlugin::new().with_store(Arc::new(SqlWebhookOutboxStore::new(db.clone()))),
        );
        assert!(!wh_app.check_config().is_ok(), "webhook {url}");
        assert!(wh_app.start().await.is_err(), "webhook start {url}");

        let dl_app = App::new()
            .without_logging()
            .config(loader.clone())
            .plugin(DeliveryPlugin::new().with_store(Arc::new(SqlDeliveryStore::new(db.clone()))));
        assert!(!dl_app.check_config().is_ok(), "delivery {url}");
        assert!(dl_app.start().await.is_err(), "delivery start {url}");

        let lg_app = App::new().without_logging().config(loader.clone()).plugin(
            LedgerPlugin::new().with_store(Arc::new(SqlLedgerStore::new(db.clone()).unwrap())),
        );
        assert!(!lg_app.check_config().is_ok(), "ledger {url}");
        assert!(lg_app.start().await.is_err(), "ledger start {url}");

        let de_app = App::new().without_logging().config(loader.clone()).plugin(
            DomainEventsPlugin::new("orders")
                .with_store(Arc::new(SqlDomainEventStore::new(db.clone()))),
        );
        assert!(!de_app.check_config().is_ok(), "domain_events {url}");
        assert!(de_app.start().await.is_err(), "domain_events start {url}");

        let seaorm_cfg = loader
            .clone()
            .with_override("database.url", url)
            .unwrap()
            .with_override("database.max_connections", 1)
            .unwrap();
        let seaorm_app = App::new()
            .without_logging()
            .config(seaorm_cfg)
            .plugin(SeaOrmPlugin::new())
            .plugin(DomainEventsPlugin::new("orders"));
        assert!(!seaorm_app.check_config().is_ok(), "seaorm {url}");
        assert!(seaorm_app.start().await.is_err(), "seaorm start {url}");

        db.close().await.expect("close");
    }

    // 文件库 SQLite 仍正常放行
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("shared_domain.db").display()
    );
    let mut opts = ConnectOptions::new(file_url);
    opts.max_connections(1).min_connections(1);
    let file_db = Database::connect(opts).await.expect("connect file sqlite");
    SqlDomainEventStore::migrate(&file_db).await.unwrap();
    let ok_app = App::new().without_logging().config(loader).plugin(
        DomainEventsPlugin::new("orders").with_store(Arc::new(SqlDomainEventStore::new(file_db))),
    );
    assert!(ok_app.check_config().is_ok());
    let running = ok_app.start().await.expect("file sqlite should start");
    running.shutdown().await.expect("shutdown");
}
