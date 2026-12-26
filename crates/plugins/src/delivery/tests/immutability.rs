use crate::delivery::{
    BundleFormat, DeliveryError, DeliveryHandle, DeliverySigningKey, MemoryDeliveryStore,
    NewBundleRelease, NewPackRelease, RevocationList, http, sha256_hex,
};
use bytes::Bytes;
use kxed_core::http::body::{Body, to_bytes};
use kxed_core::http::{Request, StatusCode};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::Barrier;

fn make_bundle(build: u64, file_name: &str, payload: &'static [u8]) -> NewBundleRelease {
    NewBundleRelease {
        app_id: "com.audit.app".to_owned(),
        channel: "stable".to_owned(),
        bundle_format: BundleFormat::WebBundle,
        version: format!("1.0.{build}"),
        build,
        min_runtime: "0.1.0".to_owned(),
        file_name: file_name.to_owned(),
        release_key_id: None,
        notes: None,
        localized_notes: BTreeMap::new(),
        bytes: Bytes::from_static(payload),
    }
}

#[tokio::test]
async fn same_name_different_content_is_rejected_and_rollback_manifest_stays_consistent() {
    let handle = Arc::new(DeliveryHandle::new(
        Arc::new(MemoryDeliveryStore::new()),
        Some(DeliverySigningKey::generate().unwrap()),
        "/_delivery",
    ));

    let first = handle
        .publish_bundle(make_bundle(5, "bundle.kxpkg.zip", b"file-5"))
        .await
        .unwrap();

    // 复用同名但不同内容发布构建 6，必须被拒绝且不得污染构建 5 的清单与资产。
    let err = handle
        .publish_bundle(make_bundle(6, "bundle.kxpkg.zip", b"file-6"))
        .await
        .unwrap_err();
    assert!(matches!(err, DeliveryError::AssetConflict { .. }));

    let active_after_conflict = handle
        .latest_active_bundle("com.audit.app", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active_after_conflict.build, 5);
    let (blob, digest) = handle
        .get_asset_with_sha256("com.audit.app", "stable", &active_after_conflict.file_name)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(blob, Bytes::from_static(b"file-5"));
    assert_eq!(digest, first.sha256);

    // 换新文件名发布构建 6，再吊销构建 6 回选构建 5，经 HTTP 拉取 latest.json 与资产摘要完全一致。
    let second = handle
        .publish_bundle(make_bundle(6, "bundle-6.kxpkg.zip", b"file-6"))
        .await
        .unwrap();
    handle
        .publish_revocation_list(RevocationList {
            app_id: "com.audit.app".to_owned(),
            sequence: 1,
            revoked_keys: Vec::new(),
            revoked_packages: vec![second.sha256],
            revoked_packs: Vec::new(),
            updated_at_ms: 1_770_000_000_000,
        })
        .await
        .unwrap();

    let router = http::router(handle.clone());
    let base = "/_delivery/updates/com.audit.app/stable";
    let manifest_resp = router
        .call_oneshot(
            Request::get(format!("{base}/latest.json"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(manifest_resp.status(), StatusCode::OK);
    let json: serde_json::Value = serde_json::from_slice(
        &to_bytes(manifest_resp.into_body(), 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    let package = &json["package"];
    assert_eq!(package["build"], 5);
    assert_eq!(package["sha256"], first.sha256);

    let asset_path = package["url"].as_str().unwrap();
    let asset_resp = router
        .call_oneshot(
            Request::get(format!("{base}/{asset_path}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(asset_resp.status(), StatusCode::OK);
    let bytes = to_bytes(asset_resp.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(bytes, Bytes::from_static(b"file-5"));
    assert_eq!(sha256_hex(&bytes), package["sha256"].as_str().unwrap());
}

#[tokio::test]
async fn direct_upload_and_pack_enforce_immutability_and_idempotency() {
    let handle = Arc::new(DeliveryHandle::new(
        Arc::new(MemoryDeliveryStore::new()),
        None,
        "/_delivery",
    ));

    let digest = handle
        .upload_asset(
            "com.audit.app",
            "stable",
            "runtime.tar.gz",
            b"payload-v1".as_slice(),
        )
        .await
        .unwrap();
    // 相同文件名且相同内容幂等成功。
    let same = handle
        .upload_asset(
            "com.audit.app",
            "stable",
            "runtime.tar.gz",
            b"payload-v1".as_slice(),
        )
        .await
        .unwrap();
    assert_eq!(same, digest);
    // 相同文件名但不同内容拒绝覆盖。
    let conflict = handle
        .upload_asset(
            "com.audit.app",
            "stable",
            "runtime.tar.gz",
            b"payload-v2".as_slice(),
        )
        .await
        .unwrap_err();
    assert!(matches!(conflict, DeliveryError::AssetConflict { .. }));

    // 分包发布与直传同样受不可变约束，校验失败不得发布新分包清单。
    let pack1 = handle
        .publish_pack(NewPackRelease {
            app_id: "com.audit.app".to_owned(),
            channel: "stable".to_owned(),
            pack_id: "game".to_owned(),
            version: "1.0.1".to_owned(),
            build: 1,
            min_shell_build: 1,
            file_name: "pack.zip".to_owned(),
            release_key_id: None,
            entry: Some("index.html".to_owned()),
            permissions: Vec::new(),
            notes: None,
            bytes: Bytes::from_static(b"pack-v1"),
        })
        .await
        .unwrap();
    let pack_conflict = handle
        .publish_pack(NewPackRelease {
            app_id: "com.audit.app".to_owned(),
            channel: "stable".to_owned(),
            pack_id: "game".to_owned(),
            version: "1.0.2".to_owned(),
            build: 2,
            min_shell_build: 1,
            file_name: "pack.zip".to_owned(),
            release_key_id: None,
            entry: Some("index.html".to_owned()),
            permissions: Vec::new(),
            notes: None,
            bytes: Bytes::from_static(b"pack-v2"),
        })
        .await
        .unwrap_err();
    assert!(matches!(pack_conflict, DeliveryError::AssetConflict { .. }));
    let latest_pack = handle
        .latest_active_pack("com.audit.app", "stable", "game")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(latest_pack.build, 1);
    assert_eq!(latest_pack.sha256, pack1.sha256);

    let pack_upload_conflict = handle
        .upload_pack_asset(
            "com.audit.app",
            "stable",
            "game",
            "pack.zip",
            b"pack-v3".as_slice(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        pack_upload_conflict,
        DeliveryError::AssetConflict { .. }
    ));
}

#[tokio::test]
async fn concurrent_memory_uploads_with_different_content_allow_only_one_winner() {
    let handle = Arc::new(DeliveryHandle::new(
        Arc::new(MemoryDeliveryStore::new()),
        None,
        "/_delivery",
    ));
    let barrier = Arc::new(Barrier::new(2));

    let h1 = Arc::clone(&handle);
    let b1 = Arc::clone(&barrier);
    let t1 = tokio::spawn(async move {
        b1.wait().await;
        h1.upload_asset(
            "com.audit.app",
            "stable",
            "race.bin",
            b"winner-a".as_slice(),
        )
        .await
    });

    let h2 = Arc::clone(&handle);
    let b2 = Arc::clone(&barrier);
    let t2 = tokio::spawn(async move {
        b2.wait().await;
        h2.upload_asset(
            "com.audit.app",
            "stable",
            "race.bin",
            b"winner-b".as_slice(),
        )
        .await
    });

    let (r1, r2) = tokio::join!(t1, t2);
    let winner_digest = match (r1.unwrap(), r2.unwrap()) {
        (Ok(d), Err(DeliveryError::AssetConflict { .. }))
        | (Err(DeliveryError::AssetConflict { .. }), Ok(d)) => d,
        other => panic!("expected exactly one Ok and one AssetConflict, got {other:?}"),
    };
    let (_, stored_digest) = handle
        .get_asset_with_sha256("com.audit.app", "stable", "race.bin")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored_digest, winner_digest);
}

#[cfg(all(feature = "delivery-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_store_enforces_atomic_immutable_blobs_under_concurrency() {
    use crate::delivery::SqlDeliveryStore;
    use crate::seaorm::sea_orm::Database;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = Arc::new(SqlDeliveryStore::new(db));
    store.ensure_schema().await.unwrap();
    let handle = Arc::new(DeliveryHandle::new(store, None, "/_delivery"));

    let first = handle
        .publish_bundle(make_bundle(5, "bundle.kxpkg.zip", b"sql-file-5"))
        .await
        .unwrap();
    let conflict = handle
        .publish_bundle(make_bundle(6, "bundle.kxpkg.zip", b"sql-file-6"))
        .await
        .unwrap_err();
    assert!(matches!(conflict, DeliveryError::AssetConflict { .. }));

    let active = handle
        .latest_active_bundle("com.audit.app", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.build, 5);
    assert_eq!(active.sha256, first.sha256);

    // 相同内容幂等通过。
    let same = handle
        .upload_asset(
            "com.audit.app",
            "stable",
            "bundle.kxpkg.zip",
            b"sql-file-5".as_slice(),
        )
        .await
        .unwrap();
    assert_eq!(same, first.sha256);

    // 并发直传同名不同内容仅一方成功，另一方收到 AssetConflict。
    let barrier = Arc::new(Barrier::new(2));
    let h1 = Arc::clone(&handle);
    let b1 = Arc::clone(&barrier);
    let t1 = tokio::spawn(async move {
        b1.wait().await;
        h1.upload_asset(
            "com.audit.app",
            "stable",
            "sql-race.bin",
            b"alpha".as_slice(),
        )
        .await
    });
    let h2 = Arc::clone(&handle);
    let b2 = Arc::clone(&barrier);
    let t2 = tokio::spawn(async move {
        b2.wait().await;
        h2.upload_asset(
            "com.audit.app",
            "stable",
            "sql-race.bin",
            b"beta".as_slice(),
        )
        .await
    });
    let (r1, r2) = tokio::join!(t1, t2);
    let winner_digest = match (r1.unwrap(), r2.unwrap()) {
        (Ok(d), Err(DeliveryError::AssetConflict { .. }))
        | (Err(DeliveryError::AssetConflict { .. }), Ok(d)) => d,
        other => panic!("expected exactly one Ok and one AssetConflict, got {other:?}"),
    };
    let (_, stored_digest) = handle
        .get_asset_with_sha256("com.audit.app", "stable", "sql-race.bin")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored_digest, winner_digest);
}
