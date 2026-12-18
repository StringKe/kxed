use crate::delivery::{
    http, sha256_hex, verify_ed25519_signature, BundleFormat, DeliveryError, DeliveryHandle,
    DeliverySigningKey, DeliveryStore, MemoryDeliveryStore, NewBundleRelease, NewPackRelease,
    NewRuntimeRelease, RevocationList, RuntimePlatformAsset,
};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, ETAG, IF_NONE_MATCH};
use axum::http::{Request, StatusCode};
use bytes::Bytes;
use std::collections::BTreeMap;
use std::sync::Arc;
use tower::ServiceExt;

#[tokio::test]
async fn bundle_runtime_pack_revocation_and_tauri_projection_flow() {
    let store: Arc<dyn DeliveryStore> = Arc::new(MemoryDeliveryStore::new());
    let key = DeliverySigningKey::generate().unwrap();
    let pub_b64 = key.public_key_base64();
    let handle = Arc::new(
        DeliveryHandle::new(store, Some(key), "/_delivery")
            .with_public_base_url(Some("https://cdn.example.com".to_owned())),
    );

    let mut localized = BTreeMap::new();
    localized.insert("zh-CN".to_owned(), "# 更新说明\n- 优化性能".to_owned());

    let bundle1 = handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.example.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.0".to_owned(),
            build: 10,
            min_runtime: "0.2.0".to_owned(),
            file_name: "bundle-10.kxpkg.zip".to_owned(),
            release_key_id: Some("key-1".to_owned()),
            notes: Some("Initial WebBundle".to_owned()),
            localized_notes: localized.clone(),
            bytes: Bytes::from_static(b"web-bundle-10"),
        })
        .await
        .unwrap();
    assert_eq!(bundle1.bundle_format, BundleFormat::WebBundle);
    assert_eq!(bundle1.sha256, sha256_hex(b"web-bundle-10"));

    // 防回滚：build <= 10 必须被拒绝
    let rollback_err = handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.example.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.0".to_owned(),
            build: 10,
            min_runtime: "0.2.0".to_owned(),
            file_name: "bundle-10b.kxpkg.zip".to_owned(),
            release_key_id: None,
            notes: None,
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"dup"),
        })
        .await
        .unwrap_err();
    assert!(matches!(
        rollback_err,
        DeliveryError::RollbackRejected { .. }
    ));

    let bundle2 = handle
        .publish_bundle(NewBundleRelease {
            app_id: "com.example.app".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::WebBundle,
            version: "1.0.1".to_owned(),
            build: 11,
            min_runtime: "0.2.0".to_owned(),
            file_name: "bundle-11.kxpkg.zip".to_owned(),
            release_key_id: Some("key-2".to_owned()),
            notes: Some("Hotfix WebBundle".to_owned()),
            localized_notes: localized,
            bytes: Bytes::from_static(b"web-bundle-11"),
        })
        .await
        .unwrap();

    // 发布原生底座 + 上传资产
    let mut platforms = BTreeMap::new();
    platforms.insert(
        "macos-aarch64".to_owned(),
        RuntimePlatformAsset {
            url: "assets/App-1.0.1-macos-aarch64.tar.gz".to_owned(),
            sha256: Some(sha256_hex(b"macos-archive")),
            size_bytes: Some(13),
            signature: Some("tauri-minisign-sig".to_owned()),
            patches: BTreeMap::new(),
        },
    );
    platforms.insert(
        "windows-x86_64".to_owned(),
        RuntimePlatformAsset {
            url: "assets/App-1.0.1-windows-x86_64.msi.zip".to_owned(),
            sha256: Some(sha256_hex(b"win-archive")),
            size_bytes: Some(11),
            signature: None,
            patches: BTreeMap::new(),
        },
    );
    handle
        .upload_asset(
            "com.example.app",
            "stable",
            "App-1.0.1-macos-aarch64.tar.gz",
            Bytes::from_static(b"macos-archive"),
        )
        .await
        .unwrap();
    handle
        .publish_runtime_release(NewRuntimeRelease {
            app_id: "com.example.app".to_owned(),
            channel: "stable".to_owned(),
            version: "1.0.1".to_owned(),
            build: 11,
            notes: Some("Runtime 1.0.1".to_owned()),
            localized_notes: BTreeMap::new(),
            platforms,
        })
        .await
        .unwrap();

    // 非法平台目标键被拒绝
    let mut bad_platforms = BTreeMap::new();
    bad_platforms.insert(
        "Bad/Target".to_owned(),
        RuntimePlatformAsset {
            url: "assets/bad.zip".to_owned(),
            sha256: None,
            size_bytes: None,
            signature: None,
            patches: BTreeMap::new(),
        },
    );
    assert!(matches!(
        handle
            .publish_runtime_release(NewRuntimeRelease {
                app_id: "com.example.app".to_owned(),
                channel: "stable".to_owned(),
                version: "1.0.2".to_owned(),
                build: 12,
                notes: None,
                localized_notes: BTreeMap::new(),
                platforms: bad_platforms,
            })
            .await
            .unwrap_err(),
        DeliveryError::InvalidInput(_)
    ));

    // 发布两个按需分包：大资源包与子应用包
    let pack_game = handle
        .publish_pack(NewPackRelease {
            app_id: "com.example.app".to_owned(),
            channel: "stable".to_owned(),
            pack_id: "mini-game".to_owned(),
            version: "1.0.0".to_owned(),
            build: 1,
            min_shell_build: 10,
            file_name: "mini-game-1.kxpkg.zip".to_owned(),
            release_key_id: Some("pack-key-1".to_owned()),
            entry: Some("index.html".to_owned()),
            permissions: vec![
                "auth.profile_readonly".to_owned(),
                "storage.scoped".to_owned(),
            ],
            notes: Some("Mini game".to_owned()),
            bytes: Bytes::from_static(b"mini-game-payload"),
        })
        .await
        .unwrap();
    let _pack_fonts = handle
        .publish_pack(NewPackRelease {
            app_id: "com.example.app".to_owned(),
            channel: "stable".to_owned(),
            pack_id: "fonts-cjk".to_owned(),
            version: "1.0.0".to_owned(),
            build: 1,
            min_shell_build: 10,
            file_name: "fonts-cjk-1.kxpkg.zip".to_owned(),
            release_key_id: None,
            entry: None,
            permissions: Vec::new(),
            notes: None,
            bytes: Bytes::from_static(b"cjk-fonts-bytes"),
        })
        .await
        .unwrap();

    let app = http::router(handle.clone());

    // 1. 拉取 latest.json 与 latest.json.sig 并验签（含 ETag 304）
    let manifest_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.example.app/stable/latest.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(manifest_resp.status(), StatusCode::OK);
    assert_eq!(manifest_resp.headers()[CACHE_CONTROL], "no-cache");
    let etag = manifest_resp.headers()[ETAG].to_str().unwrap().to_owned();
    let manifest_bytes = axum::body::to_bytes(manifest_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();

    let not_modified = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.example.app/stable/latest.json")
                .header(IF_NONE_MATCH, etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);

    let sig_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.example.app/stable/latest.json.sig")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sig_resp.status(), StatusCode::OK);
    let sig_bytes = axum::body::to_bytes(sig_resp.into_body(), 4096)
        .await
        .unwrap();
    verify_ed25519_signature(
        &pub_b64,
        &manifest_bytes,
        std::str::from_utf8(&sig_bytes).unwrap(),
    )
    .unwrap();

    let manifest_json: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest_json["package"]["format"], "web_bundle");
    assert_eq!(manifest_json["package"]["build"], 11);
    assert_eq!(manifest_json["package"]["releaseKeyId"], "key-2");
    assert_eq!(manifest_json["packs"]["mini-game"]["minShellBuild"], 10);
    assert_eq!(manifest_json["packs"]["mini-game"]["entry"], "index.html");
    assert_eq!(
        manifest_json["packs"]["mini-game"]["permissions"][0],
        "auth.profile_readonly"
    );

    // 2. Tauri Updater 兼容投影 tauri.json
    let tauri_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.example.app/stable/tauri.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(tauri_resp.status(), StatusCode::OK);
    assert_eq!(tauri_resp.headers()[CACHE_CONTROL], "no-cache");
    let tauri_bytes = axum::body::to_bytes(tauri_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let tauri_json: serde_json::Value = serde_json::from_slice(&tauri_bytes).unwrap();
    assert_eq!(tauri_json["version"], "1.0.1");
    assert!(tauri_json["pub_date"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        tauri_json["platforms"]["macos-aarch64"]["signature"],
        "tauri-minisign-sig"
    );
    assert_eq!(
        tauri_json["platforms"]["darwin-aarch64"]["url"],
        "https://cdn.example.com/_delivery/updates/com.example.app/stable/assets/App-1.0.1-macos-aarch64.tar.gz"
    );
    assert_eq!(
        tauri_json["platforms"]["windows-x86_64"]["signature"],
        sha256_hex(b"win-archive")
    );

    // 3. 分包清单 packs/<pack-id>/pack.json + 签名 + 分包资产下载
    let pack_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.example.app/stable/packs/mini-game/pack.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pack_resp.status(), StatusCode::OK);
    let pack_bytes = axum::body::to_bytes(pack_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();

    let pack_sig_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.example.app/stable/packs/mini-game/pack.json.sig")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pack_sig_resp.status(), StatusCode::OK);
    let pack_sig_bytes = axum::body::to_bytes(pack_sig_resp.into_body(), 4096)
        .await
        .unwrap();
    verify_ed25519_signature(
        &pub_b64,
        &pack_bytes,
        std::str::from_utf8(&pack_sig_bytes).unwrap(),
    )
    .unwrap();

    let pack_asset_resp = app
        .clone()
        .oneshot(
            Request::get(
                "/_delivery/updates/com.example.app/stable/packs/mini-game/assets/mini-game-1.kxpkg.zip",
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pack_asset_resp.status(), StatusCode::OK);
    assert_eq!(
        pack_asset_resp.headers()[CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert_eq!(
        pack_asset_resp.headers()["x-content-sha256"],
        pack_game.sha256
    );

    // 4. 吊销主包 build 11 与单个分包 mini-game（不影响 fonts-cjk）
    handle
        .publish_revocation_list(RevocationList {
            app_id: "com.example.app".to_owned(),
            sequence: 1,
            revoked_keys: vec!["retired-key".to_owned()],
            revoked_packages: vec![bundle2.sha256.clone()],
            revoked_packs: vec!["mini-game".to_owned()],
            updated_at_ms: 1_770_000_000_000,
        })
        .await
        .unwrap();

    // 旧 sequence 防重放
    let seq_err = handle
        .publish_revocation_list(RevocationList {
            app_id: "com.example.app".to_owned(),
            sequence: 1,
            revoked_keys: Vec::new(),
            revoked_packages: Vec::new(),
            revoked_packs: Vec::new(),
            updated_at_ms: 1_770_000_000_001,
        })
        .await
        .unwrap_err();
    assert!(matches!(
        seq_err,
        DeliveryError::RevocationSequenceRejected { .. }
    ));

    // 主包回退到 build 10，mini-game 分包从清单消失且单包端点返回 404，fonts-cjk 保留
    let after_rev = handle
        .build_signed_manifest("com.example.app", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_rev.manifest.package.as_ref().unwrap().build, 10);
    let after_rev_json: serde_json::Value = serde_json::from_slice(&after_rev.json_bytes).unwrap();
    assert_eq!(after_rev_json["package"]["releaseKeyId"], "key-1");
    assert!(!after_rev.manifest.packs.contains_key("mini-game"));
    assert!(after_rev.manifest.packs.contains_key("fonts-cjk"));

    let revoked_pack_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/updates/com.example.app/stable/packs/mini-game/pack.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoked_pack_resp.status(), StatusCode::NOT_FOUND);

    // revocations.json.sig 必须是对 revocations.json 响应体原始字节的签名，客户端先验签再解析
    let rev_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/revocations/com.example.app/revocations.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rev_resp.status(), StatusCode::OK);
    let rev_bytes = axum::body::to_bytes(rev_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let rev_sig_resp = app
        .clone()
        .oneshot(
            Request::get("/_delivery/revocations/com.example.app/revocations.json.sig")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rev_sig_resp.status(), StatusCode::OK);
    let rev_sig_bytes = axum::body::to_bytes(rev_sig_resp.into_body(), 4096)
        .await
        .unwrap();
    verify_ed25519_signature(
        &pub_b64,
        &rev_bytes,
        std::str::from_utf8(&rev_sig_bytes).unwrap(),
    )
    .unwrap();
    let rev_json: serde_json::Value = serde_json::from_slice(&rev_bytes).unwrap();
    assert_eq!(rev_json["sequence"], 1);
    assert_eq!(rev_json["revoked_keys"][0], "retired-key");
    assert_eq!(rev_json["revoked_packages"][0], bundle2.sha256);
    assert_eq!(rev_json["revoked_packs"][0], "mini-game");
}
