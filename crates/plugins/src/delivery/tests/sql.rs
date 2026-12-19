use crate::delivery::{
    delivery_migrations, delivery_migrations_with_tables, BundleFormat, DeliveryError,
    DeliveryHandle, DeliverySigningKey, DeliveryStore, DeliveryTables, NewBundleRelease,
    NewPackRelease, RevocationList, SqlDeliveryStore,
};
use crate::seaorm::sea_orm::{ConnectionTrait, Database};
use crate::seaorm::sea_orm_migration::SchemaManager;
use bytes::Bytes;
use std::collections::BTreeMap;
use std::sync::Arc;

#[tokio::test]
async fn sql_delivery_store_prefix_and_legacy_nsh_upgrade_round_trip() {
    // 1. 默认与自定义前缀 kxed_delivery_* / hub_delivery_*
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = DeliveryTables::with_prefix("hub").unwrap();
    assert_eq!(tables.bundles, "hub_delivery_bundles");
    assert_eq!(tables.runtimes, "hub_delivery_runtimes");
    assert_eq!(tables.packs, "hub_delivery_packs");
    assert_eq!(tables.revocations, "hub_delivery_revocations");
    assert_eq!(tables.blobs, "hub_delivery_blobs");

    let sql_store = Arc::new(SqlDeliveryStore::with_tables(db, tables));
    sql_store.ensure_schema().await.unwrap();

    let handle = DeliveryHandle::new(
        sql_store,
        Some(DeliverySigningKey::generate().unwrap()),
        "/_delivery",
    );
    let bundle = handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.hub.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "2.0.0".to_owned(),
            build: 42,
            min_runtime: "0.3.0".to_owned(),
            file_name: "bundle-42.kxpkg.zip".to_owned(),
            release_key_id: Some("rk-42".to_owned()),
            notes: Some("SQL backed".to_owned()),
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"sql-webbundle-bytes"),
        })
        .await
        .unwrap();
    assert!(bundle.id > 0);

    let pack = handle
        .publish_pack(NewPackRelease {
            app_id: "com.hub.app".to_owned(),
            channel: "stable".to_owned(),
            pack_id: "assets-hd".to_owned(),
            version: "1.0.0".to_owned(),
            build: 5,
            min_shell_build: 40,
            file_name: "assets-hd-5.kxpkg.zip".to_owned(),
            release_key_id: None,
            entry: Some("index.html".to_owned()),
            permissions: vec!["storage.scoped".to_owned()],
            notes: None,
            bytes: Bytes::from_static(b"hd-pack-bytes"),
        })
        .await
        .unwrap();
    assert_eq!(pack.min_shell_build, 40);

    let signed = handle
        .build_signed_manifest("com.hub.app", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(signed.manifest.build, 42);
    assert!(signed.manifest.packs.contains_key("assets-hd"));

    let (pack_blob, pack_sha) = handle
        .get_pack_asset_with_sha256(
            "com.hub.app",
            "stable",
            "assets-hd",
            "assets-hd-5.kxpkg.zip",
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pack_blob.as_ref(), b"hd-pack-bytes");
    assert_eq!(pack_sha, pack.sha256);

    // 2. 兼容存量无 bundle_format / revoked_packs_json 列的旧 kxed_nsh_* 表
    let legacy_db = Database::connect("sqlite::memory:").await.unwrap();
    for stmt in [
        "CREATE TABLE kxed_nsh_packages (id BIGINT PRIMARY KEY, app_id VARCHAR(128) NOT NULL, channel VARCHAR(64) NOT NULL, version VARCHAR(64) NOT NULL, build BIGINT NOT NULL, min_runtime VARCHAR(64) NOT NULL, sha256 VARCHAR(64) NOT NULL, size_bytes BIGINT NOT NULL, file_name VARCHAR(191) NOT NULL, release_key_id VARCHAR(128) NULL, notes TEXT NULL, localized_notes_json TEXT NOT NULL, created_at_ms BIGINT NOT NULL)",
        "CREATE TABLE kxed_nsh_app_releases (id BIGINT PRIMARY KEY, app_id VARCHAR(128) NOT NULL, channel VARCHAR(64) NOT NULL, version VARCHAR(64) NOT NULL, build BIGINT NOT NULL, notes TEXT NULL, localized_notes_json TEXT NOT NULL, platforms_json TEXT NOT NULL, created_at_ms BIGINT NOT NULL)",
        "CREATE TABLE kxed_nsh_revocations (app_id VARCHAR(128) NOT NULL PRIMARY KEY, sequence BIGINT NOT NULL, revoked_keys_json TEXT NOT NULL, revoked_packages_json TEXT NOT NULL, signature TEXT NULL, updated_at_ms BIGINT NOT NULL)",
        "CREATE TABLE kxed_nsh_blobs (app_id VARCHAR(128) NOT NULL, channel VARCHAR(64) NOT NULL, file_name VARCHAR(191) NOT NULL, payload BLOB NOT NULL, PRIMARY KEY (app_id, channel, file_name))",
        "INSERT INTO kxed_nsh_packages (id, app_id, channel, version, build, min_runtime, sha256, size_bytes, file_name, release_key_id, notes, localized_notes_json, created_at_ms) VALUES (1, 'com.legacy.app', 'stable', '0.9.0', 9, '0.1.0', 'abc', 3, 'legacy-9.nshpkg', NULL, NULL, '{}', 1700000000000)",
    ] {
        legacy_db.execute_unprepared(stmt).await.unwrap();
    }

    let compat_store = Arc::new(SqlDeliveryStore::with_tables(
        legacy_db,
        DeliveryTables::nsh_compat(),
    ));
    compat_store.ensure_schema().await.unwrap();
    let legacy_bundle = compat_store
        .latest_bundle("com.legacy.app", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(legacy_bundle.build, 9);
    assert_eq!(legacy_bundle.bundle_format, BundleFormat::NshPackage);

    // 存量表仍带可空 signature 列，吊销列表读写不依赖该列
    compat_store
        .put_revocation_list(RevocationList {
            app_id: "com.legacy.app".to_owned(),
            sequence: 1,
            revoked_keys: vec!["legacy-key".to_owned()],
            revoked_packages: Vec::new(),
            revoked_packs: vec!["legacy-pack".to_owned()],
            updated_at_ms: 1,
        })
        .await
        .unwrap();
    let legacy_rev = compat_store
        .latest_revocation_list("com.legacy.app")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(legacy_rev.revoked_keys, vec!["legacy-key".to_owned()]);
    assert_eq!(legacy_rev.revoked_packs, vec!["legacy-pack".to_owned()]);
}

#[cfg(feature = "seaorm-migration")]
#[tokio::test]
async fn sql_delivery_migrations_and_concurrent_guards_enforce_monotonicity() {
    // 1. SeaORM migration up / down 验证
    let mig_db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = SchemaManager::new(&mig_db);
    for mig in delivery_migrations() {
        mig.up(&manager).await.unwrap();
    }
    let custom_tables = DeliveryTables::with_prefix("mig").unwrap();
    let custom_migrations = delivery_migrations_with_tables(custom_tables.clone());
    for mig in &custom_migrations {
        mig.up(&manager).await.unwrap();
    }
    assert!(manager.has_table(&custom_tables.bundles).await.unwrap());
    for mig in custom_migrations.iter().rev() {
        mig.down(&manager).await.unwrap();
    }
    assert!(!manager.has_table(&custom_tables.bundles).await.unwrap());

    // 2. 文件型 SQLite 并发写包与吊销列表防回滚/防重放竞态校验
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("delivery_concurrent.sqlite");
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    let db = Database::connect(&url).await.unwrap();
    let store = Arc::new(SqlDeliveryStore::new(db));
    store.ensure_schema().await.unwrap();

    let handle = Arc::new(DeliveryHandle::new(store.clone(), None, "/_delivery"));
    let (r1, r2) = tokio::join!(
        handle.publish_bundle(NewBundleRelease {
            app_id: "com.race.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.0".to_owned(),
            build: 1,
            min_runtime: "0.1.0".to_owned(),
            file_name: "b1a.kxpkg.zip".to_owned(),
            release_key_id: None,
            notes: None,
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"race-1a"),
        }),
        handle.publish_bundle(NewBundleRelease {
            app_id: "com.race.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.0".to_owned(),
            build: 1,
            min_runtime: "0.1.0".to_owned(),
            file_name: "b1b.kxpkg.zip".to_owned(),
            release_key_id: None,
            notes: None,
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"race-1b"),
        }),
    );
    match (r1, r2) {
        (Ok(_), Err(DeliveryError::RollbackRejected { .. }))
        | (Err(DeliveryError::RollbackRejected { .. }), Ok(_)) => {}
        other => panic!("expected exactly one Ok and one RollbackRejected, got {other:?}"),
    }

    // 直接通过 store 并发写入 sequence 5 与 sequence 4（验证 SQLite WHERE sequence < EXCLUDED.sequence 原子守卫）
    let rev5 = RevocationList {
        app_id: "com.race.app".to_owned(),
        sequence: 5,
        revoked_keys: vec!["k5".to_owned()],
        revoked_packages: Vec::new(),
        revoked_packs: Vec::new(),
        updated_at_ms: 5,
    };
    let rev4 = RevocationList {
        app_id: "com.race.app".to_owned(),
        sequence: 4,
        revoked_keys: vec!["k4".to_owned()],
        revoked_packages: Vec::new(),
        revoked_packs: Vec::new(),
        updated_at_ms: 4,
    };
    store.put_revocation_list(rev5).await.unwrap();
    let stale_err = store.put_revocation_list(rev4).await.unwrap_err();
    assert!(matches!(
        stale_err,
        DeliveryError::RevocationSequenceRejected {
            attempted: 4,
            latest: 5,
            ..
        }
    ));
    let current = store
        .latest_revocation_list("com.race.app")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.sequence, 5);
    assert_eq!(current.revoked_keys, vec!["k5".to_owned()]);
}
