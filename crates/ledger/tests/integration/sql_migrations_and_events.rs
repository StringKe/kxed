use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use kxed_core::command::CommandProcess;
use kxed_core::testing::PluginHarness;
use kxed_ledger::{
    AccountFlags, AppCtxLedger, CreateAccountResult, CreateTransferResult, LedgerBackendKind,
    LedgerConfig, LedgerDomainEvent, LedgerEventSink, LedgerPlugin, Transfer, TransferFlags,
};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};

use crate::make_account;

struct EmptyMigrator;

impl MigratorTrait for EmptyMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

async fn sqlite_table_names(db: &DatabaseConnection) -> Vec<String> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        ))
        .await
        .expect("query sqlite_master");
    rows.into_iter()
        .map(|row| row.try_get::<String>("", "name").expect("table name"))
        .collect()
}

#[tokio::test]
async fn command_process_skips_ddl_and_plugin_migrations_drive_schema_creation() {
    let mut cfg = LedgerConfig::default();
    cfg.backend = LedgerBackendKind::Sql;

    let mut harness = PluginHarness::new()
        .state(CommandProcess)
        .config_override("database.url", "sqlite::memory:")
        .config(cfg)
        .plugin(SeaOrmPlugin::new().migrate::<EmptyMigrator>(MigrationLock::new("ledger.cmd")))
        .plugin(LedgerPlugin::new().with_table_prefix("fin"))
        .boot()
        .await
        .expect("boot ledger in command process");

    let db = harness
        .require_state::<DatabaseConnection>()
        .expect("database connection");
    let before = sqlite_table_names(&db).await;
    assert!(
        !before.iter().any(|name| name.contains("ledger_")),
        "CommandProcess must not create ledger tables during start(): {before:?}"
    );

    let migrations = harness
        .require_state::<SeaOrmMigrations>()
        .expect("SeaOrmMigrations");
    let status = migrations.status().await.expect("migration status");
    assert!(
        status
            .iter()
            .any(|item| item.name == "m20261221_000001_fin_ledger_groups" && !item.applied),
        "expected pending ledger PluginMigration, got: {status:?}"
    );

    migrations.up(None).await.expect("apply plugin migrations");

    let after = sqlite_table_names(&db).await;
    for expected in [
        "fin_ledger_accounts",
        "fin_ledger_events",
        "fin_ledger_groups",
        "fin_ledger_tombstones",
        "fin_ledger_transfers",
    ] {
        assert!(
            after.iter().any(|n| n == expected),
            "missing {expected}: {after:?}"
        );
    }

    let service = harness.app().ledger().expect("ledger service");
    let created = service
        .create_accounts("g-mig", vec![make_account(1, 1, 100, AccountFlags::NONE)])
        .await
        .expect("create account after migration");
    assert_eq!(created, vec![CreateAccountResult::Ok]);

    harness.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn config_table_prefix_isolates_sql_tables_in_service_process() {
    let mut cfg = LedgerConfig::default();
    cfg.backend = LedgerBackendKind::Sql;
    cfg.table_prefix = Some("cfgpay".to_owned());

    let mut harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config(cfg)
        .plugin(SeaOrmPlugin::new())
        .plugin(LedgerPlugin::new())
        .boot()
        .await
        .expect("boot sql ledger with config table_prefix");

    let db = harness
        .require_state::<DatabaseConnection>()
        .expect("database connection");
    let names = sqlite_table_names(&db).await;
    for expected in [
        "cfgpay_ledger_accounts",
        "cfgpay_ledger_events",
        "cfgpay_ledger_groups",
        "cfgpay_ledger_tombstones",
        "cfgpay_ledger_transfers",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "missing {expected}: {names:?}"
        );
    }
    assert!(
        !names.iter().any(|n| n.starts_with("kxed_ledger_")),
        "unexpected default tables: {names:?}"
    );

    harness.shutdown().await.expect("shutdown");
}

#[derive(Default)]
struct RecordingSink {
    events: Mutex<Vec<LedgerDomainEvent>>,
    panic_on_first: AtomicBool,
}

impl LedgerEventSink for RecordingSink {
    fn on_event(&self, event: LedgerDomainEvent) {
        if self.panic_on_first.swap(false, Ordering::AcqRel) {
            panic!("simulated listener panic");
        }
        self.events.lock().unwrap().push(event);
    }
}

#[tokio::test]
async fn ledger_plugin_emits_batch_and_snapshot_events_and_isolates_sink_panics() {
    let sink = Arc::new(RecordingSink {
        events: Mutex::new(Vec::new()),
        panic_on_first: AtomicBool::new(true),
    });

    let mut harness = PluginHarness::new()
        .plugin(LedgerPlugin::new().with_event_sink(Arc::clone(&sink) as Arc<dyn LedgerEventSink>))
        .boot()
        .await
        .expect("boot memory ledger with event sink");

    let service = harness.app().ledger().expect("ledger service");
    let group = "ev-shard";

    // 首批触发 sink panic 模拟，验证提交路径不会被毒化。
    let created = service
        .create_accounts(
            group,
            vec![
                make_account(1, 1, 100, AccountFlags::NONE),
                make_account(2, 1, 101, AccountFlags::NONE),
            ],
        )
        .await
        .expect("create accounts");
    assert_eq!(
        created,
        vec![CreateAccountResult::Ok, CreateAccountResult::Ok]
    );

    let transferred = service
        .create_transfers(
            group,
            vec![Transfer::new(500, 1, 2, 250, 1, 1, TransferFlags::NONE)],
        )
        .await
        .expect("create transfer");
    assert_eq!(
        transferred,
        vec![CreateTransferResult::Ok {
            effective_amount: 250
        }]
    );

    let snap = service.save_snapshot(group).await.expect("save snapshot");
    assert_eq!(snap.commit_seq, 2);

    let events = sink.events.lock().unwrap().clone();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0].event_name(), "ledger.batch.committed");
    assert_eq!(events[0].group_id(), group);
    assert_eq!(events[0].commit_seq(), 2);
    match &events[0] {
        LedgerDomainEvent::BatchCommitted(batch) => {
            assert_eq!(batch.committed_transfer_ids, vec![500]);
            assert_eq!(batch.accounts_count, 2);
        }
        other => panic!("expected BatchCommitted, got {other:?}"),
    }

    assert_eq!(events[1].event_name(), "ledger.snapshot.saved");
    assert_eq!(events[1].commit_seq(), 2);
    match &events[1] {
        LedgerDomainEvent::SnapshotSaved(saved) => {
            assert_eq!(saved.accounts_count, 2);
            assert_eq!(saved.transfers_count, 1);
        }
        other => panic!("expected SnapshotSaved, got {other:?}"),
    }

    // 验证事件载荷可序列化/反序列化，便于桥接统一 EventEmitter / Outbox。
    for event in &events {
        let json = serde_json::to_string(event).expect("serialize event");
        let decoded: LedgerDomainEvent = serde_json::from_str(&json).expect("deserialize event");
        assert_eq!(&decoded, event);
    }

    harness.shutdown().await.expect("shutdown");
}
