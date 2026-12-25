#![cfg(feature = "seaorm-sqlite")]

use super::super::*;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppErr, ConfigLoader};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DbBackend, SqliteTransactionMode, Statement,
    TransactionOptions, TransactionTrait,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

pub(super) type Entry = (Level, BTreeMap<String, String>);

#[derive(Clone, Default)]
pub(super) struct Logs(Arc<Mutex<Vec<Entry>>>);

impl Logs {
    pub(super) fn matching(&self, message: &str) -> Vec<Entry> {
        let entries = self.0.lock().unwrap();
        entries
            .iter()
            .filter(|(_, fields)| fields.get("message").map(String::as_str) == Some(message))
            .cloned()
            .collect()
    }

    fn find(&self, message: &str) -> Option<Entry> {
        self.matching(message).into_iter().next()
    }

    fn count(&self, message: &str) -> usize {
        self.matching(message).len()
    }
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_plugins::seaorm")
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let entry = (*event.metadata().level(), fields.0);
        self.0.lock().unwrap().push(entry);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn manager(loader: ConfigLoader) -> PluginManager {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(loader.load().unwrap())
        .unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager
}

/// 启动失败只返回稳定类别，驱动给出的错误码必须进日志，连接串不能进日志。
#[tokio::test]
async fn connection_failures_log_the_driver_cause_without_the_url() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("missing").join("secret.db");
    let url = format!("sqlite:{}?mode=ro", path.display());
    let mut manager = manager(
        ConfigLoader::testing()
            .with_override("database.url", url)
            .unwrap(),
    );

    let error = manager.boot().await.expect_err("boot must fail");
    assert!(error.to_string().contains("database connection failed"));
    let (level, fields) = logs.find("database connection failed").expect("no log");
    assert_eq!(level, Level::WARN);
    assert_eq!(fields["kind"], "database");
    assert_eq!(fields["code"], "14");
    assert!(fields.values().all(|value| !value.contains("secret")));
}

/// 探测降级时写一条带原因的日志，恢复前不重复。
#[tokio::test]
async fn degraded_probes_log_the_cause_once() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let mut manager = manager(
        ConfigLoader::testing()
            .with_override("database.url", "sqlite::memory:")
            .unwrap()
            .with_override("database.health_check_interval", "1s")
            .unwrap()
            .with_override("database.health_check_failure_threshold", 1)
            .unwrap(),
    );
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    connection.close_by_ref().await.unwrap();

    let message = "database health check failed; readiness degraded";
    for _ in 0..60 {
        if logs.find(message).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (level, fields) = logs.find(message).expect("degradation was not logged");
    assert_eq!(level, Level::WARN);
    assert_eq!(fields["kind"], "pool_closed");
    // 下一轮探测仍失败时只写 debug，见到它即说明降级之后又探测过一次。
    logged(&logs, "database health check still failing").await;
    assert_eq!(logs.count(message), 1);
    manager.shutdown().await.unwrap();
}

/// 业务池占满时探测转给复查池，数据库照常应答，readiness 不转红。
#[tokio::test]
async fn a_saturated_pool_keeps_readiness_while_the_database_answers() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let mut manager = manager(
        ConfigLoader::testing()
            .with_override("database.url", "sqlite::memory:")
            .unwrap()
            .with_override("database.max_connections", 1)
            .unwrap()
            .with_override("database.health_check_interval", "1s")
            .unwrap()
            .with_override("database.health_check_timeout", "200ms")
            .unwrap()
            .with_override("database.health_check_failure_threshold", 1)
            .unwrap(),
    );
    manager.boot().await.unwrap();
    let readiness = manager.readiness();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();

    let transaction = connection.begin().await.unwrap();
    // 探测循环先结算一轮结论再开始下一轮：见到第二次占满告警时，第一次的结论已经写进 readiness。
    let exhausted = "database business pool gave no responsive connection; the probe pool answered";
    let deadline = Instant::now() + EVENT_LIMIT;
    while logs.count(exhausted) < 2 {
        assert!(
            Instant::now() < deadline,
            "the saturated pool was not probed twice"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        readiness.statuses().iter().all(|status| status.ready),
        "pool saturation must not degrade readiness"
    );
    drop(transaction);
    manager.shutdown().await.unwrap();
}

async fn logged(logs: &Logs, message: &str) -> Entry {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        if let Some(entry) = logs.find(message) {
            return entry;
        }
        assert!(Instant::now() < deadline, "`{message}` was not logged");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 具名库文件在运行期被删：池内连接到 `max_lifetime` 后重开失败，周期探测告警一次；文件重建后写恢复日志。
#[tokio::test]
async fn named_probes_warn_when_the_file_goes_away_and_log_the_recovery() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let root = tempfile::tempdir().unwrap();
    let analytics = root.path().join("analytics.sqlite");
    std::fs::File::create(&analytics).unwrap();
    let url =
        |path: &std::path::Path, mode: &str| format!("sqlite://{}?mode={mode}", path.display());
    let mut manager = manager(
        ConfigLoader::testing()
            .with_override("database.url", url(&root.path().join("main.sqlite"), "rwc"))
            .unwrap()
            .with_override("database.max_lifetime", "1s")
            .unwrap()
            .with_override("database.health_check_interval", "2s")
            .unwrap()
            .with_override("database.connections.analytics.url", url(&analytics, "rw"))
            .unwrap()
            .with_override("database.connections.analytics.max_connections", 1)
            .unwrap()
            .with_override("database.connections.analytics.min_connections", 0)
            .unwrap(),
    );
    manager.boot().await.unwrap();

    std::fs::remove_file(&analytics).unwrap();
    let failed = "named database health check failed";
    let (level, fields) = logged(&logs, failed).await;
    assert_eq!(level, Level::WARN);
    assert_eq!(fields["connection"], "analytics");
    assert!(fields.contains_key("kind"), "{fields:?}");
    assert!(
        fields
            .values()
            .all(|value| !value.contains("analytics.sqlite"))
    );

    std::fs::File::create(&analytics).unwrap();
    let (level, fields) = logged(&logs, "named database health check recovered").await;
    assert_eq!(level, Level::INFO);
    assert_eq!(fields["connection"], "analytics");
    assert_eq!(logs.count(failed), 1, "a failing connection warns once");
    manager.shutdown().await.unwrap();
}

/// 另一连接持有写锁时 `BEGIN IMMEDIATE` 真实得到 `SQLITE_BUSY`：`transaction` 重放到锁释放，`work` 只执行并提交一次。
#[tokio::test]
async fn a_real_sqlite_busy_is_replayed_until_the_lock_is_released() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let root = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        root.path().join("busy.sqlite").display()
    );
    let holder = Database::connect(&url).await.unwrap();
    holder
        .execute_unprepared("CREATE TABLE notes (body TEXT NOT NULL)")
        .await
        .unwrap();
    let mut options = ConnectOptions::new(url);
    options.map_sqlx_sqlite_opts(|sqlite| sqlite.busy_timeout(Duration::ZERO));
    let worker = Database::connect(options).await.unwrap();
    let immediate = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let held = holder.begin_with_options(immediate).await.unwrap();
    held.execute_unprepared("INSERT INTO notes (body) VALUES ('held')")
        .await
        .unwrap();

    let replaying = "database transaction conflicted; replaying";
    let watch = logs.clone();
    let release = async move {
        logged(&watch, replaying).await;
        held.commit().await.unwrap();
    };
    let runs = AtomicU32::new(0);
    let work = transaction(&worker, 100, |txn| {
        runs.fetch_add(1, Ordering::SeqCst);
        async move {
            txn.execute_unprepared("INSERT INTO notes (body) VALUES ('replayed')")
                .await?;
            Ok::<_, AppErr>(())
        }
    });
    let ((), written) = tokio::join!(release, work);
    written.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(logs.matching(replaying)[0].0, Level::DEBUG);
    let count = Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) AS n FROM notes");
    let row = holder.query_one_raw(count).await.unwrap().unwrap();
    assert_eq!(row.try_get::<i64>("", "n").unwrap(), 2);
}

#[cfg(feature = "seaorm-migration")]
#[tokio::test]
async fn traced_migration_failure_surfaces_on_failing_ddl() {
    use kxed_core::testing::PluginHarness;
    use sea_orm::DbErr;
    use sea_orm_migration::async_trait::async_trait;
    use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

    struct FailingDdlMigration<const ID: u16>;
    impl<const ID: u16> MigrationName for FailingDdlMigration<ID> {
        fn name(&self) -> &str {
            "m20261216_000099_alter_missing_table"
        }
    }
    #[async_trait]
    impl<const ID: u16> MigrationTrait for FailingDdlMigration<ID> {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            manager
                .get_connection()
                .execute_unprepared(&format!("ALTER TABLE e3_missing_{ID} ADD COLUMN ghost INT"))
                .await
                .map(drop)
        }
    }

    struct FailingMigrator<const ID: u16>;
    #[async_trait]
    impl<const ID: u16> MigratorTrait for FailingMigrator<ID> {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(FailingDdlMigration::<ID>)]
        }
    }

    async fn check<const ID: u16>() {
        let logs = Logs::default();
        let _guard = tracing::subscriber::set_default(logs.clone());
        let dir = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            dir.path().join("fail.sqlite").display()
        );
        let err = match PluginHarness::new()
            .config_override("database.url", url.as_str())
            .plugin(
                SeaOrmPlugin::new()
                    .migrate::<FailingMigrator<ID>>(MigrationLock::new("kxed.e3.fail")),
            )
            .boot()
            .await
        {
            Ok(_) => panic!("failing migration must fail boot"),
            Err(err) => err,
        };
        let message = format!("no such table: e3_missing_{ID}");
        assert!(err.to_string().contains(&message), "{err}");

        let (level, fields) = logs.find("database migration step failed").unwrap();
        assert_eq!(level, Level::ERROR);
        assert_eq!(fields["migration"], FailingDdlMigration::<ID>.name());
        assert_eq!(fields["direction"], "up");
        assert!(fields["error"].contains(&message), "{fields:?}");
    }
    check::<0>().await;
    check::<1>().await;
    check::<123>().await;
    check::<{ u16::MAX }>().await;
}
