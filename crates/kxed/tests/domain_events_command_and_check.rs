#![cfg(all(
    feature = "testing",
    feature = "domain-events-mesh",
    feature = "domain-events-sql",
    feature = "seaorm-sqlite",
    feature = "seaorm-migration"
))]
//! 验证 DomainEvents 出站路由在命令进程（`migrate up` 与普通业务命令）、服务进程与 `config check` 下的一致契约。

use kxed::command::Record;
use kxed::config::ConfigLoader;
use kxed::plugins::domain_events::DomainEventsPlugin;
use kxed::plugins::mesh::{MeshConfig, MeshPlugin};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed_core::SecretString;
use sea_orm::{ConnectionTrait, Database, Statement};
use std::path::Path;

const PSK: &str = "0123456789abcdef0123456789abcdef";

#[derive(Command)]
#[command(name = "de-cmd-probe", about = "verify command process startup")]
struct ProbeCommand;

impl Command for ProbeCommand {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        Ok(Record::new().field("ok", true).into())
    }
}

fn sqlite_url(dir: &Path) -> String {
    format!("sqlite://{}?mode=rwc", dir.join("app.sqlite").display())
}

fn base_loader(db_url: &str, role: &str, mesh_enabled: bool) -> ConfigLoader {
    let mut loader = ConfigLoader::testing()
        .with_override("database.url", db_url)
        .unwrap()
        .with_override("database.auto_migrate", "off")
        .unwrap()
        .with_override("server.role", role)
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("mesh.enabled", mesh_enabled)
        .unwrap()
        .with_override("domain_events.enabled", true)
        .unwrap()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.allow_process_local", vec!["task_storage"])
        .unwrap();
    if mesh_enabled {
        loader = loader
            .with_override("mesh.bind", "127.0.0.1:0")
            .unwrap()
            .with_override("mesh.psk", PSK)
            .unwrap();
    }
    loader
}

fn routed_app(loader: ConfigLoader, mesh: MeshPlugin) -> App {
    App::new()
        .without_logging()
        .config(loader)
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.de.migrate")))
        .plugin(mesh)
        .plugin(DomainEventsPlugin::new("gw-orders").with_route(
            "orders.created",
            "analytics-orders",
            "gw-analytics",
        ))
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn migrate_up_succeeds_with_outbound_routes_when_mesh_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let db_url = sqlite_url(dir.path());
    // 预建空文件以通过命令进程相对/绝对路径检查并模拟真实目标库。
    let db = Database::connect(&db_url).await.unwrap();
    drop(db);

    let outcome = routed_app(base_loader(&db_url, "web", false), MeshPlugin::new())
        .call(["migrate", "up", "--json"])
        .await;
    assert_eq!(
        outcome.code, 0,
        "migrate up must succeed when mesh.enabled=false: stdout={} stderr={}",
        outcome.stdout, outcome.stderr
    );

    let db = Database::connect(&db_url).await.unwrap();
    let stmt = Statement::from_string(
        db.get_database_backend(),
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'kxed_domain_outbox'",
    );
    let count: i64 = db
        .query_one_raw(stmt)
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(count, 1, "migrate up must apply domain_events migrations");

    let status = routed_app(base_loader(&db_url, "web", false), MeshPlugin::new())
        .call(["migrate", "status", "--json"])
        .await;
    assert_eq!(status.code, 0, "{}", status.stderr);
    let rows: Value = serde_json::from_str(&status.stdout).unwrap();
    assert!(
        rows.as_array().is_some_and(
            |items| !items.is_empty() && items.iter().all(|r| r["status"] == "applied")
        ),
        "expected all migrations applied: {rows}"
    );
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn service_start_and_config_check_both_reject_outbound_routes_when_mesh_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let db_url = sqlite_url(dir.path());
    let db = Database::connect(&db_url).await.unwrap();
    drop(db);

    for role in ["all", "web", "worker"] {
        let report =
            routed_app(base_loader(&db_url, role, false), MeshPlugin::new()).check_config();
        assert!(
            !report.is_ok(),
            "config check must reject role={role} when mesh.enabled=false"
        );
        assert!(
            report
                .errors
                .iter()
                .any(|err| err.contains("no delivery transport")),
            "role={role} errors={:?}",
            report.errors
        );

        let cli = routed_app(base_loader(&db_url, role, false), MeshPlugin::new())
            .call(["config", "check"])
            .await;
        assert_eq!(
            cli.code, 78,
            "CLI config check must exit 78 for role={role}: {} {}",
            cli.stdout, cli.stderr
        );

        let start_err = routed_app(base_loader(&db_url, role, false), MeshPlugin::new())
            .start()
            .await
            .err()
            .expect("service start must reject disabled mesh with outbound routes");
        assert!(
            start_err.to_string().contains("no delivery transport"),
            "role={role} start_err={start_err}"
        );
    }

    // 启用 Mesh（配置文件或 with_config）后 config check 放行；with_config(disabled) 仍拦截。
    let ok_cfg = routed_app(base_loader(&db_url, "web", true), MeshPlugin::new()).check_config();
    assert!(
        ok_cfg.is_ok(),
        "mesh.enabled=true should pass: {:?}",
        ok_cfg.errors
    );

    let mut override_enabled = MeshConfig::default();
    override_enabled.enabled = true;
    override_enabled.bind = Some("127.0.0.1:0".to_owned());
    override_enabled.psk = Some(SecretString::from(PSK.to_owned()));
    let ok_override = routed_app(
        base_loader(&db_url, "web", false),
        MeshPlugin::new().with_config(override_enabled),
    )
    .check_config();
    assert!(
        ok_override.is_ok(),
        "MeshPlugin::with_config(enabled) should pass: {:?}",
        ok_override.errors
    );

    let mut override_disabled = MeshConfig::default();
    override_disabled.enabled = false;
    let err_override = routed_app(
        base_loader(&db_url, "web", true),
        MeshPlugin::new().with_config(override_disabled),
    )
    .check_config();
    assert!(
        !err_override.is_ok()
            && err_override
                .errors
                .iter()
                .any(|err| err.contains("no delivery transport")),
        "MeshPlugin::with_config(disabled) must fail config check: {:?}",
        err_override.errors
    );
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn business_command_succeeds_with_split_role_and_disabled_mesh() {
    let dir = tempfile::tempdir().unwrap();
    let db_url = sqlite_url(dir.path());
    let db = Database::connect(&db_url).await.unwrap();
    drop(db);

    // 业务命令不加 fabric.allow_process_local 也能在 server.role=web + mesh.enabled=false 下执行。
    let loader = ConfigLoader::testing()
        .with_override("database.url", db_url.as_str())
        .unwrap()
        .with_override("database.auto_migrate", "worker_only")
        .unwrap()
        .with_override("server.role", "web")
        .unwrap()
        .with_override("server.multi_process", true)
        .unwrap()
        .with_override("mesh.enabled", false)
        .unwrap()
        .with_override("domain_events.enabled", true)
        .unwrap()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap();

    let outcome = routed_app(loader, MeshPlugin::new())
        .call(["de-cmd-probe", "--json"])
        .await;
    assert_eq!(
        outcome.code, 0,
        "business command must not be blocked by multi-process or mesh checks: {} {}",
        outcome.stdout, outcome.stderr
    );
    let body: Value = serde_json::from_str(&outcome.stdout).unwrap();
    assert_eq!(body["ok"], true);
}
