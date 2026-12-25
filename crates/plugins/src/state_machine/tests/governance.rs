use crate::state_machine::tests::core::{OrderData, OrderEvent, order_definition};
use crate::state_machine::{
    FireOptions, StateMachineEventKind, StateMachineHandle, StateMachinePlugin,
    StateMachineTransitionEvent, redact_identifier,
};
use kxed_core::debug_trace::TraceRegistry;
use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn state_machine_emits_redacted_events_and_registers_trace_contributor() {
    let seen = Arc::new(Mutex::new(Vec::<StateMachineTransitionEvent>::new()));
    let seen_cb = Arc::clone(&seen);

    let mut running = PluginHarness::new()
        .plugin(
            StateMachinePlugin::new().with_event_listener(Arc::new(move |event| {
                seen_cb.lock().unwrap().push(event.clone());
            })),
        )
        .boot()
        .await
        .unwrap();

    let registry = running.require_state::<TraceRegistry>().unwrap();
    assert!(
        registry
            .panels()
            .iter()
            .any(|panel| panel.id == "state_machine"),
        "build() must register StateMachineTraceContributor"
    );

    let handle = running.require_state::<StateMachineHandle>().unwrap();
    let mut rx = handle.subscribe_events();
    let sm = handle.bind(order_definition(Arc::new(AtomicUsize::new(0))));

    sm.create("secret-order-987654", OrderData { amount_cents: 4200 })
        .await
        .unwrap();
    sm.fire(
        "secret-order-987654",
        OrderEvent::Submit,
        FireOptions::new()
            .with_actor("alice@secret.example.com")
            .with_key("raw-idem-token-999")
            .with_metadata(serde_json::json!({ "secret_note": "do-not-leak" })),
    )
    .await
    .unwrap();
    // 触发非法转移产生 Rejected 脱敏事件。
    let _ = sm
        .fire(
            "secret-order-987654",
            OrderEvent::Submit,
            FireOptions::new().with_actor("bob@secret.example.com"),
        )
        .await;

    let created = rx.try_recv().unwrap();
    let transitioned = rx.try_recv().unwrap();
    let rejected = rx.try_recv().unwrap();
    assert_eq!(created.kind, StateMachineEventKind::Created);
    assert_eq!(transitioned.kind, StateMachineEventKind::Transitioned);
    assert_eq!(rejected.kind, StateMachineEventKind::Rejected);
    assert!(transitioned.has_idempotency_key);
    assert_eq!(
        transitioned.entity_id_redacted,
        redact_identifier("secret-order-987654")
    );
    assert_eq!(
        transitioned.actor_redacted.as_deref(),
        Some(redact_identifier("alice@secret.example.com").as_str())
    );
    let serialized = serde_json::to_string(&transitioned).unwrap();
    assert!(!serialized.contains("secret-order-987654"));
    assert!(!serialized.contains("alice@secret.example.com"));
    assert!(!serialized.contains("raw-idem-token-999"));
    assert!(!serialized.contains("do-not-leak"));
    assert_eq!(seen.lock().unwrap().len(), 3);

    running.shutdown().await.unwrap();
}

#[cfg(all(
    any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ),
    feature = "seaorm-sqlite"
))]
#[test]
fn database_backend_preflight_and_process_local_surfaces_stay_consistent() {
    let missing_seaorm = ProcessLocalProbe::new(
        ConfigLoader::testing()
            .with_override("state_machine.backend", "database")
            .unwrap()
            .load()
            .unwrap(),
        Vec::new(),
    );
    assert!(StateMachinePlugin::check_type_config(&missing_seaorm).is_err());
    assert!(
        StateMachinePlugin::new()
            .check_config(&missing_seaorm)
            .is_err()
    );
    assert!(
        StateMachinePlugin::new()
            .process_local_surfaces(&missing_seaorm)
            .is_err()
    );

    let registered = vec![PluginId::of::<crate::seaorm::SeaOrmPlugin>()];
    let sqlite_mem = ProcessLocalProbe::new(
        ConfigLoader::testing()
            .with_override("state_machine.backend", "database")
            .unwrap()
            .with_override("database.url", "sqlite::memory:")
            .unwrap()
            .load()
            .unwrap(),
        registered.clone(),
    );
    let surfaces = StateMachinePlugin::new()
        .process_local_surfaces(&sqlite_mem)
        .unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].surface, ProcessLocalSurface::StateMachine);

    let sqlite_file = ProcessLocalProbe::new(
        ConfigLoader::testing()
            .with_override("state_machine.backend", "database")
            .unwrap()
            .with_override("database.url", "sqlite:///tmp/kxed-sm-shared.db")
            .unwrap()
            .load()
            .unwrap(),
        registered,
    );
    assert!(
        StateMachinePlugin::new()
            .process_local_surfaces(&sqlite_file)
            .unwrap()
            .is_empty()
    );
}

#[cfg(all(
    any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ),
    feature = "seaorm-sqlite",
    feature = "seaorm-migration"
))]
#[tokio::test]
async fn state_machine_skips_command_ddl_and_publishes_migrations_only_for_sql_backend() {
    use crate::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
    use kxed_core::ProcessTopology;
    use kxed_core::command::CommandProcess;
    use kxed_core::plugin::PluginManager;
    use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

    async fn has_table(db: &DatabaseConnection, table: &str) -> bool {
        db.query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
            [table.into()],
        ))
        .await
        .unwrap()
        .is_some()
    }

    let dir = tempfile::tempdir().unwrap();
    let cmd_file = dir.path().join("sm_cmd.sqlite");
    std::fs::File::create(&cmd_file).unwrap();
    let cmd_url = format!("sqlite://{}?mode=rwc", cmd_file.display());

    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("database.url", cmd_url.as_str())
        .unwrap()
        .with_override("state_machine.backend", "database")
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.register(StateMachinePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let db = manager.app_state().require::<DatabaseConnection>().unwrap();
    assert!(!has_table(&db, "kxed_sm_instances").await);
    manager.shutdown().await.unwrap();

    // memory 后端不发布 SQL 迁移。
    let mem_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("sm_mem_mig.sqlite").display()
    );
    let mut mem = PluginHarness::new()
        .config_override("database.url", mem_url.as_str())
        .config_override("state_machine.backend", "memory")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.sm.mem")))
        .plugin(StateMachinePlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = mem.require_state::<SeaOrmMigrations>().unwrap();
    assert!(migrations.plugin_migration_names().is_empty());
    let db = mem.require_state::<DatabaseConnection>().unwrap();
    assert!(!has_table(&db, "kxed_sm_instances").await);
    mem.shutdown().await.unwrap();

    // database 后端自动发布并执行 SQL 迁移。
    let sql_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("sm_sql_mig.sqlite").display()
    );
    let mut sql = PluginHarness::new()
        .config_override("database.url", sql_url.as_str())
        .config_override("state_machine.backend", "database")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("kxed.test.sm.sql")))
        .plugin(StateMachinePlugin::new())
        .boot()
        .await
        .unwrap();
    let migrations = sql.require_state::<SeaOrmMigrations>().unwrap();
    assert!(
        migrations
            .plugin_migration_names()
            .iter()
            .any(|name| name.contains("kxed_state_machine_tables"))
    );
    let db = sql.require_state::<DatabaseConnection>().unwrap();
    assert!(has_table(&db, "kxed_sm_instances").await);
    sql.shutdown().await.unwrap();
}
