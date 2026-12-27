use crate::delivery::{
    BundleFormat, DeliveryEvent, DeliveryEventKind, DeliveryHandle, DeliveryPlugin,
    MemoryDeliveryStore, NewBundleRelease, RevocationList,
};
use bytes::Bytes;
use kxed_core::debug_trace::TraceRegistry;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[test]
fn delivery_preflight_and_process_local_surfaces_stay_consistent() {
    // 非法 signing_key_base64 在 check_type_config 与 check_config 均被拒绝。
    let bad_probe = ProcessLocalProbe::new(
        ConfigLoader::testing()
            .with_override("delivery.signing_key_base64", "!!!not-base64!!!")
            .unwrap()
            .load()
            .unwrap(),
        Vec::new(),
    );
    assert!(DeliveryPlugin::check_type_config(&bad_probe).is_err());
    assert!(DeliveryPlugin::new().check_config(&bad_probe).is_err());

    // 默认内存后端与显式注入的内存存储都必须登记进程内拓扑面。
    let ok_probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let uses = DeliveryPlugin::new()
        .process_local_surfaces(&ok_probe)
        .unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::ObjectStore);

    let custom = DeliveryPlugin::new()
        .with_store(Arc::new(MemoryDeliveryStore::new()))
        .process_local_surfaces(&ok_probe)
        .unwrap();
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0].surface, ProcessLocalSurface::ObjectStore);
}

#[tokio::test]
async fn delivery_emits_redacted_events_and_registers_trace_contributor() {
    let seen = Arc::new(Mutex::new(Vec::<DeliveryEvent>::new()));
    let seen_cb = Arc::clone(&seen);
    let mut running = PluginHarness::new()
        .plugin(
            DeliveryPlugin::new().with_event_listener(Arc::new(move |event| {
                seen_cb.lock().unwrap().push(event.clone());
            })),
        )
        .boot()
        .await
        .unwrap();

    let registry = running.require_state::<TraceRegistry>().unwrap();
    assert!(registry.panels().iter().any(|panel| panel.id == "delivery"));

    let handle = running.require_state::<DeliveryHandle>().unwrap();
    let mut rx = handle.subscribe_events();
    handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.demo.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.0".to_owned(),
            build: 1,
            min_runtime: "0.1.0".to_owned(),
            file_name: "b1.zip".to_owned(),
            release_key_id: Some("rk-secret-1".to_owned()),
            notes: Some("top-secret-release-note".to_owned()),
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"raw-secret-binary"),
        })
        .await
        .unwrap();
    handle
        .publish_revocation_list(RevocationList {
            app_id: "com.demo.app".to_owned(),
            sequence: 1,
            revoked_keys: vec!["revoked-key-secret".to_owned()],
            revoked_packages: Vec::new(),
            revoked_packs: Vec::new(),
            updated_at_ms: 1_700_000_000_000,
        })
        .await
        .unwrap();

    let ev1 = rx.try_recv().unwrap();
    let ev2 = rx.try_recv().unwrap();
    assert_eq!(ev1.kind, DeliveryEventKind::BundlePublished);
    assert_eq!(ev2.kind, DeliveryEventKind::RevocationPublished);
    assert_eq!(ev2.revoked_count, Some(1));
    let json1 = serde_json::to_string(&ev1).unwrap();
    let json2 = serde_json::to_string(&ev2).unwrap();
    assert!(!json1.contains("top-secret-release-note"));
    assert!(!json1.contains("raw-secret-binary"));
    assert!(!json2.contains("revoked-key-secret"));
    assert_eq!(seen.lock().unwrap().len(), 2);

    running.shutdown().await.unwrap();
}

#[cfg(all(feature = "delivery-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn delivery_command_process_skips_ddl_while_normal_start_creates_tables() {
    use crate::seaorm::SeaOrmPlugin;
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
    let db_file = dir.path().join("delivery_cmd.sqlite");
    std::fs::File::create(&db_file).unwrap();
    let url = format!("sqlite://{}?mode=rwc", db_file.display());

    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("database.url", url.as_str())
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager
        .register(DeliveryPlugin::new().with_sql_store())
        .unwrap();
    manager.boot().await.unwrap();
    let db = manager.app_state().require::<DatabaseConnection>().unwrap();
    assert!(!has_table(&db, "kxed_delivery_bundles").await);
    manager.shutdown().await.unwrap();

    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .plugin(SeaOrmPlugin::new())
        .plugin(DeliveryPlugin::new().with_sql_store())
        .boot()
        .await
        .unwrap();
    let db = running.require_state::<DatabaseConnection>().unwrap();
    assert!(has_table(&db, "kxed_delivery_bundles").await);
    running.shutdown().await.unwrap();
}
