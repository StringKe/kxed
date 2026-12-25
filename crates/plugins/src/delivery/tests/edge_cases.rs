use crate::delivery::{
    BundleFormat, DeliveryError, DeliveryHandle, DeliverySigningKey, DeliveryStore,
    MemoryDeliveryStore, NewBundleRelease, NewPackRelease, NewRuntimeRelease, RevocationList,
    RuntimePatchAsset, RuntimePlatformAsset, http, sha256_hex,
};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, ETAG, IF_NONE_MATCH};
use axum::http::{Request, StatusCode};
use bytes::Bytes;
use std::collections::BTreeMap;
use std::sync::Arc;
use tower::ServiceExt;

#[tokio::test]
async fn rollback_rejection_preserves_existing_blob_and_validates_runtime_urls() {
    let store: Arc<dyn DeliveryStore> = Arc::new(MemoryDeliveryStore::new());
    let handle = Arc::new(DeliveryHandle::new(store, None, "/_delivery"));

    let b1 = handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.cas.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.0".to_owned(),
            build: 5,
            min_runtime: "0.1.0".to_owned(),
            file_name: "latest.kxpkg.zip".to_owned(),
            release_key_id: Some("rk-1".to_owned()),
            notes: None,
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"healthy-build-5"),
        })
        .await
        .unwrap();

    // 使用同名文件与相等/更低 build 重放，必须拒绝且不能覆盖 build 5 资产
    let err = handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.cas.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "0.9.0".to_owned(),
            build: 5,
            min_runtime: "0.1.0".to_owned(),
            file_name: "latest.kxpkg.zip".to_owned(),
            release_key_id: None,
            notes: None,
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"poisoned-overwrite"),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, DeliveryError::RollbackRejected { .. }));

    let (blob, digest) = handle
        .get_asset_with_sha256("com.cas.app", "stable", "latest.kxpkg.zip")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(blob.as_ref(), b"healthy-build-5");
    assert_eq!(digest, b1.sha256);

    // 分包回滚同样不能覆盖原有分包资产
    let p1 = handle
        .publish_pack(NewPackRelease {
            app_id: "com.cas.app".to_owned(),
            channel: "stable".to_owned(),
            pack_id: "dict".to_owned(),
            version: "1.0.0".to_owned(),
            build: 3,
            min_shell_build: 1,
            file_name: "dict.kxpkg.zip".to_owned(),
            release_key_id: Some("pk-1".to_owned()),
            entry: None,
            permissions: Vec::new(),
            notes: None,
            bytes: Bytes::from_static(b"healthy-pack-3"),
        })
        .await
        .unwrap();
    let pack_err = handle
        .publish_pack(NewPackRelease {
            app_id: "com.cas.app".to_owned(),
            channel: "stable".to_owned(),
            pack_id: "dict".to_owned(),
            version: "1.0.0".to_owned(),
            build: 2,
            min_shell_build: 1,
            file_name: "dict.kxpkg.zip".to_owned(),
            release_key_id: None,
            entry: None,
            permissions: Vec::new(),
            notes: None,
            bytes: Bytes::from_static(b"poisoned-pack"),
        })
        .await
        .unwrap_err();
    assert!(matches!(pack_err, DeliveryError::RollbackRejected { .. }));
    let (pack_blob, pack_digest) = handle
        .get_pack_asset_with_sha256("com.cas.app", "stable", "dict", "dict.kxpkg.zip")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pack_blob.as_ref(), b"healthy-pack-3");
    assert_eq!(pack_digest, p1.sha256);

    // 校验空的平台 URL 或补丁 URL 被拒绝
    let mut bad_platforms = BTreeMap::new();
    bad_platforms.insert(
        "macos-aarch64".to_owned(),
        RuntimePlatformAsset {
            url: "   ".to_owned(),
            sha256: None,
            size_bytes: None,
            signature: None,
            patches: BTreeMap::new(),
        },
    );
    assert!(matches!(
        handle
            .publish_runtime_release(NewRuntimeRelease {
                app_id: "com.cas.app".to_owned(),
                channel: "stable".to_owned(),
                version: "1.0.0".to_owned(),
                build: 1,
                notes: None,
                localized_notes: BTreeMap::new(),
                platforms: bad_platforms,
            })
            .await
            .unwrap_err(),
        DeliveryError::InvalidInput(_)
    ));

    let mut bad_patches = BTreeMap::new();
    bad_patches.insert(
        "0.9.0".to_owned(),
        RuntimePatchAsset {
            url: "".to_owned(),
            sha256: sha256_hex(b"x"),
            size_bytes: 1,
        },
    );
    let mut platforms_with_bad_patch = BTreeMap::new();
    platforms_with_bad_patch.insert(
        "linux-x86_64".to_owned(),
        RuntimePlatformAsset {
            url: "assets/app.tar.gz".to_owned(),
            sha256: None,
            size_bytes: None,
            signature: None,
            patches: bad_patches,
        },
    );
    assert!(matches!(
        handle
            .publish_runtime_release(NewRuntimeRelease {
                app_id: "com.cas.app".to_owned(),
                channel: "stable".to_owned(),
                version: "1.0.0".to_owned(),
                build: 1,
                notes: None,
                localized_notes: BTreeMap::new(),
                platforms: platforms_with_bad_patch,
            })
            .await
            .unwrap_err(),
        DeliveryError::InvalidInput(_)
    ));
}

#[tokio::test]
async fn notes_pack_aliases_asset_304_key_revocation_and_tauri_404_work() {
    let store: Arc<dyn DeliveryStore> = Arc::new(MemoryDeliveryStore::new());
    let key = DeliverySigningKey::generate().unwrap();
    let handle = Arc::new(DeliveryHandle::new(store, Some(key), "/_delivery"));

    let mut localized = BTreeMap::new();
    localized.insert("en-US".to_owned(), "# Release Notes".to_owned());
    handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.edge.app".to_owned(),
            channel: "beta".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.0".to_owned(),
            build: 1,
            min_runtime: "0.1.0".to_owned(),
            file_name: "b1.kxpkg.zip".to_owned(),
            release_key_id: Some("compromised-key".to_owned()),
            notes: None,
            localized_notes: localized,
            bytes: Bytes::from_static(b"bundle-1"),
        })
        .await
        .unwrap();

    handle
        .publish_pack(NewPackRelease {
            app_id: "com.edge.app".to_owned(),
            channel: "beta".to_owned(),
            pack_id: "voice".to_owned(),
            version: "1.0.0".to_owned(),
            build: 1,
            min_shell_build: 1,
            file_name: "voice-1.kxpkg.zip".to_owned(),
            release_key_id: Some("compromised-key".to_owned()),
            entry: None,
            permissions: Vec::new(),
            notes: None,
            bytes: Bytes::from_static(b"voice-pack-1"),
        })
        .await
        .unwrap();

    let app = http::router(handle.clone());

    // 无 platforms 时 tauri.json 返回 404
    let tauri_404 = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.edge.app/beta/tauri.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(tauri_404.status(), StatusCode::NOT_FOUND);

    // 多语言 notes.en-US.md 与 packs/<pack-id>/latest.json 别名
    let notes_ok = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.edge.app/beta/notes.en-US.md")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(notes_ok.status(), StatusCode::OK);
    assert_eq!(notes_ok.headers()[CACHE_CONTROL], "no-cache");

    let pack_alias = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.edge.app/beta/packs/voice/latest.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pack_alias.status(), StatusCode::OK);

    // 资产 ETag 304 Not Modified
    let asset_ok = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.edge.app/beta/assets/b1.kxpkg.zip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset_ok.status(), StatusCode::OK);
    let asset_etag = asset_ok.headers()[ETAG].to_str().unwrap().to_owned();
    let asset_304 = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.edge.app/beta/assets/b1.kxpkg.zip")
                .header(IF_NONE_MATCH, asset_etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset_304.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(
        asset_304.headers()[CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );

    // 按密钥 ID 吊销后，该密钥签发的包与分包均被吊销并从缓存淘汰
    handle
        .publish_revocation_list(RevocationList {
            app_id: "com.edge.app".to_owned(),
            sequence: 1,
            revoked_keys: vec!["COMPROMISED-KEY".to_owned()],
            revoked_packages: Vec::new(),
            revoked_packs: Vec::new(),
            updated_at_ms: 1_770_000_000_000,
        })
        .await
        .unwrap();
    assert!(
        handle
            .build_signed_manifest("com.edge.app", "beta")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        handle
            .build_signed_pack_manifest("com.edge.app", "beta", "voice")
            .await
            .unwrap()
            .is_none()
    );
}
