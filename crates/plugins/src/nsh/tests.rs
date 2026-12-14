use super::{
    http, sha256_hex, verify_ed25519_signature, web, MemoryNshStore, NewNshAppRelease,
    NewNshPackage, NshError, NshHandle, NshPlatformAsset, NshRevocationList, NshSigningKey,
    NshStore, NshWebConfig,
};
use crate::delivery::{BundleFormat, DeliveryHandle, MemoryDeliveryStore, NewBundleRelease};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use bytes::Bytes;
use std::collections::BTreeMap;
use std::sync::Arc;
use tower::ServiceExt;

#[test]
fn ed25519_signing_key_round_trips_and_rejects_tampering() {
    let key = NshSigningKey::generate().unwrap();
    let pub_b64 = key.public_key_base64();
    let payload = br#"{"version":"1.2.0","build":12}"#;
    let sig = key.sign_base64(payload);

    verify_ed25519_signature(&pub_b64, payload, &sig).unwrap();
    assert!(verify_ed25519_signature(&pub_b64, b"tampered", &sig).is_err());

    // 32-byte seed loading
    let seed_key = NshSigningKey::from_seed(&[7u8; 32]).unwrap();
    let sig2 = seed_key.sign_base64(payload);
    verify_ed25519_signature(&seed_key.public_key_base64(), payload, &sig2).unwrap();
}

#[tokio::test]
async fn ota_package_publish_rollback_guard_revocation_and_http_routes() {
    let store: Arc<dyn NshStore> = Arc::new(MemoryNshStore::new());
    let key = NshSigningKey::generate().unwrap();
    let pub_b64 = key.public_key_base64();
    let handle = Arc::new(NshHandle::new(store, Some(key), "/_nsh"));

    let mut localized = BTreeMap::new();
    localized.insert("zh-CN".to_owned(), "# 更新说明\n- 修复问题".to_owned());

    let pkg1 = handle
        .publish_package(NewNshPackage {
            app_id: "com.example.notes".to_owned(),
            channel: "stable".to_owned(),
            version: "1.0.0".to_owned(),
            build: 10,
            min_runtime: "0.2.0".to_owned(),
            file_name: "com.example.notes-10.nshpkg".to_owned(),
            release_key_id: Some("key-1".to_owned()),
            notes: Some("Initial OTA".to_owned()),
            localized_notes: localized.clone(),
            bytes: b"fake-nshpkg-build-10".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(pkg1.sha256, sha256_hex(b"fake-nshpkg-build-10"));

    // 防回滚：build <= 10 必须被拒绝
    let err = handle
        .publish_package(NewNshPackage {
            app_id: "com.example.notes".to_owned(),
            channel: "stable".to_owned(),
            version: "1.0.0".to_owned(),
            build: 10,
            min_runtime: "0.2.0".to_owned(),
            file_name: "com.example.notes-10b.nshpkg".to_owned(),
            release_key_id: None,
            notes: None,
            localized_notes: BTreeMap::new(),
            bytes: b"dup".to_vec(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, NshError::RollbackRejected { .. }));

    // 发布 build 11
    let pkg2 = handle
        .publish_package(NewNshPackage {
            app_id: "com.example.notes".to_owned(),
            channel: "stable".to_owned(),
            version: "1.0.1".to_owned(),
            build: 11,
            min_runtime: "0.2.0".to_owned(),
            file_name: "com.example.notes-11.nshpkg".to_owned(),
            release_key_id: Some("key-2".to_owned()),
            notes: Some("Hotfix".to_owned()),
            localized_notes: localized,
            bytes: b"fake-nshpkg-build-11".to_vec(),
        })
        .await
        .unwrap();

    // 同时发布原生 App 更新资产
    let mut platforms = BTreeMap::new();
    platforms.insert(
        "macos-aarch64".to_owned(),
        NshPlatformAsset {
            url: "assets/Notes-1.0.1-macos-aarch64.tar.gz".to_owned(),
            sha256: Some(sha256_hex(b"macos-archive")),
            size_bytes: Some(13),
            patches: BTreeMap::new(),
        },
    );
    handle
        .upload_asset(
            "com.example.notes",
            "stable",
            "Notes-1.0.1-macos-aarch64.tar.gz",
            b"macos-archive".to_vec(),
        )
        .await
        .unwrap();
    handle
        .publish_app_release(NewNshAppRelease {
            app_id: "com.example.notes".to_owned(),
            channel: "stable".to_owned(),
            version: "1.0.1".to_owned(),
            build: 11,
            notes: Some("App release 1.0.1".to_owned()),
            localized_notes: BTreeMap::new(),
            platforms,
        })
        .await
        .unwrap();

    let app = http::router(handle.clone());

    // 1. 拉取 latest.json 与 latest.json.sig 并验签
    let manifest_resp = app
        .clone()
        .oneshot(
            Request::get("/_nsh/updates/com.example.notes/stable/latest.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(manifest_resp.status(), StatusCode::OK);
    let manifest_bytes = axum::body::to_bytes(manifest_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();

    let sig_resp = app
        .clone()
        .oneshot(
            Request::get("/_nsh/updates/com.example.notes/stable/latest.json.sig")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sig_resp.status(), StatusCode::OK);
    let sig_bytes = axum::body::to_bytes(sig_resp.into_body(), 4096)
        .await
        .unwrap();
    let sig_str = std::str::from_utf8(&sig_bytes).unwrap();
    verify_ed25519_signature(&pub_b64, &manifest_bytes, sig_str).unwrap();

    let manifest_json: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest_json["build"], 11);
    assert_eq!(manifest_json["package"]["sha256"], pkg2.sha256);
    assert_eq!(
        manifest_json["localizedNotes"]["zh-CN"]["url"],
        "notes.zh-CN.md"
    );

    // 2. 拉取多语言发行说明
    let notes_resp = app
        .clone()
        .oneshot(
            Request::get("/_nsh/updates/com.example.notes/stable/notes.zh-CN.md")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(notes_resp.status(), StatusCode::OK);

    // 3. 下载同源 .nshpkg 资产
    let asset_resp = app
        .clone()
        .oneshot(
            Request::get(
                "/_nsh/updates/com.example.notes/stable/assets/com.example.notes-11.nshpkg",
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset_resp.status(), StatusCode::OK);
    assert_eq!(
        asset_resp
            .headers()
            .get("x-content-sha256")
            .unwrap()
            .to_str()
            .unwrap(),
        pkg2.sha256
    );

    // 4. 吊销 build 11 后，latest.json 自动过滤已吊销包并回退到未吊销的 build 10
    handle
        .publish_revocation_list(NshRevocationList {
            app_id: "com.example.notes".to_owned(),
            sequence: 1,
            revoked_keys: Vec::new(),
            revoked_packages: vec![pkg2.sha256.clone()],
            signature: Some("root-sig".to_owned()),
            updated_at_ms: 1_770_000_000_000,
        })
        .await
        .unwrap();

    // 旧 sequence 必须被拒绝
    let seq_err = handle
        .publish_revocation_list(NshRevocationList {
            app_id: "com.example.notes".to_owned(),
            sequence: 1,
            revoked_keys: Vec::new(),
            revoked_packages: Vec::new(),
            signature: None,
            updated_at_ms: 1_770_000_000_001,
        })
        .await
        .unwrap_err();
    assert!(matches!(
        seq_err,
        NshError::RevocationSequenceRejected { .. }
    ));

    let rev_resp = app
        .clone()
        .oneshot(
            Request::get("/_nsh/revocations/com.example.notes/revocations.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rev_resp.status(), StatusCode::OK);

    let after_rev = handle
        .latest_active_package("com.example.notes", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_rev.build, pkg1.build);
}

#[tokio::test]
async fn nsh_web_static_hosting_serves_wasm_spa_fallback_and_blocks_traversal() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "<html>NSH Web</html>").unwrap();
    std::fs::write(dir.path().join("runtime.wasm"), b"\0asm\x01\0\0\0").unwrap();

    let cfg = NshWebConfig::static_dir("/app", dir.path());
    let router = web::router(&cfg);

    let root = router
        .clone()
        .oneshot(Request::get("/app").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(root.status(), StatusCode::OK);
    assert_eq!(root.headers().get("cache-control").unwrap(), "no-cache");

    let wasm = router
        .clone()
        .oneshot(
            Request::get("/app/runtime.wasm")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wasm.status(), StatusCode::OK);
    assert_eq!(
        wasm.headers().get("content-type").unwrap(),
        "application/wasm"
    );
    assert_eq!(
        wasm.headers().get("cache-control").unwrap(),
        "no-cache",
        "a fixed name must revalidate"
    );

    // SPA 路由回退到 index.html
    let spa = router
        .clone()
        .oneshot(
            Request::get("/app/settings/profile")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spa.status(), StatusCode::OK);

    // 缺失的静态资产返回 404，不回退 HTML
    let missing_js = router
        .clone()
        .oneshot(Request::get("/app/missing.js").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(missing_js.status(), StatusCode::NOT_FOUND);

    // 路径穿越被拒绝
    let traversal = router
        .clone()
        .oneshot(
            Request::get("/app/..%2Fsecret.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(traversal.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn nsh_facade_shares_delivery_handle_and_serves_nsh_prefix() {
    let store = Arc::new(MemoryDeliveryStore::new());
    let key = NshSigningKey::generate().unwrap();
    let pub_b64 = key.public_key_base64();
    let delivery = Arc::new(DeliveryHandle::new(store, Some(key), "/_delivery"));
    let nsh = Arc::new(NshHandle::from_delivery_with_prefix(
        delivery.clone(),
        "/_nsh",
    ));

    let pkg = delivery
        .publish_bundle(NewBundleRelease {
            app_id: "com.shared.nsh".to_owned(),
            channel: "stable".to_owned(),
            bundle_format: BundleFormat::NshPackage,
            version: "1.0.0".to_owned(),
            build: 7,
            min_runtime: "0.2.0".to_owned(),
            file_name: "com.shared.nsh-7.nshpkg".to_owned(),
            release_key_id: None,
            notes: Some("Shared delivery".to_owned()),
            localized_notes: BTreeMap::new(),
            bytes: Bytes::from_static(b"shared-nshpkg-payload"),
        })
        .await
        .unwrap();

    // 经 NshHandle 可见且经 /_nsh HTTP 路由可读
    let active = nsh
        .latest_active_package("com.shared.nsh", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.sha256, pkg.sha256);

    let router = http::router(nsh);
    let resp = router
        .clone()
        .oneshot(
            Request::get("/_nsh/updates/com.shared.nsh/stable/latest.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let sig_resp = router
        .oneshot(
            Request::get("/_nsh/updates/com.shared.nsh/stable/latest.json.sig")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sig_resp.status(), StatusCode::OK);
    let sig = axum::body::to_bytes(sig_resp.into_body(), 4096)
        .await
        .unwrap();
    verify_ed25519_signature(&pub_b64, &body, std::str::from_utf8(&sig).unwrap()).unwrap();
}

#[test]
fn nsh_plugin_with_shared_delivery_declares_dependency_and_routes() {
    use super::NshPlugin;
    use kxed_core::plugin::{Plugin, PluginDeclaration};
    use kxed_core::{ConfigLoader, ConfigRepository};

    let mut decl = PluginDeclaration::default();
    let plugin = NshPlugin::new().with_shared_delivery();
    plugin.declare(&mut decl);

    let repo: ConfigRepository = ConfigLoader::testing().load().unwrap();
    let routes = plugin.routes(&repo).unwrap();
    assert!(routes
        .iter()
        .any(|r| r.path == "/_nsh/updates/{app_id}/{channel}/{file}"));
    assert!(routes
        .iter()
        .any(|r| r.path == "/_nsh/updates/{app_id}/{channel}/packs/{pack_id}/{file}"));
}

#[cfg(all(feature = "nsh-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_nsh_store_with_custom_table_prefix_round_trips_and_enforces_guards() {
    use super::SqlNshStore;
    use crate::seaorm::sea_orm::Database;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = super::NshTables::with_prefix("hub").unwrap();
    assert_eq!(tables.packages, "hub_nsh_packages");
    assert_eq!(tables.app_releases, "hub_nsh_app_releases");
    assert_eq!(tables.revocations, "hub_nsh_revocations");
    assert_eq!(tables.blobs, "hub_nsh_blobs");

    let sql_store = Arc::new(SqlNshStore::with_tables(db, tables));
    sql_store.ensure_schema().await.unwrap();

    let handle = NshHandle::new(sql_store, Some(NshSigningKey::generate().unwrap()), "/_nsh");
    let pkg = handle
        .publish_package(NewNshPackage {
            app_id: "com.hub.desktop".to_owned(),
            channel: "stable".to_owned(),
            version: "2.0.0".to_owned(),
            build: 42,
            min_runtime: "0.3.0".to_owned(),
            file_name: "com.hub.desktop-42.nshpkg".to_owned(),
            release_key_id: Some("rk-42".to_owned()),
            notes: Some("SQL backed".to_owned()),
            localized_notes: BTreeMap::new(),
            bytes: b"sql-nshpkg-bytes".to_vec(),
        })
        .await
        .unwrap();
    assert!(pkg.id > 0);

    let signed = handle
        .build_signed_manifest("com.hub.desktop", "stable")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(signed.manifest.build, 42);
    assert!(signed.signature_base64.is_some());

    let blob = handle
        .get_asset("com.hub.desktop", "stable", "com.hub.desktop-42.nshpkg")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(blob, b"sql-nshpkg-bytes");
}

#[tokio::test]
async fn nsh_web_caches_only_content_hashed_files_for_a_year() {
    let dir = tempfile::tempdir().unwrap();
    // 部署目录自己带时间戳，不能让里面的固定名文件变成长缓存。
    let root = &dir.path().join("release.20261214093000");
    std::fs::create_dir_all(root.join("browser.51da39d2f0")).unwrap();
    std::fs::create_dir_all(root.join("assets")).unwrap();
    for name in [
        "index.html",
        "sw.js",
        "manifest.webmanifest",
        "nsh.3ba3676485.wasm",
        "browser.51da39d2f0/dom.js",
        "assets/kx.4f9c2b7d0e1a3c5b7d9f1e3a5c7b9d1f3e5a7c9b1d3f5e7a9c1b3d5f7e9a1c3b.png",
    ] {
        std::fs::write(root.join(name), b"x").unwrap();
    }
    let router = web::router(&NshWebConfig::static_dir("/app", root));
    let cache_of = |path: &'static str| {
        let router = router.clone();
        async move {
            let res = router
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "{path}");
            res.headers()["cache-control"].to_str().unwrap().to_owned()
        }
    };
    for fixed in ["/app/sw.js", "/app/manifest.webmanifest", "/app/settings"] {
        assert_eq!(cache_of(fixed).await, "no-cache", "{fixed}");
    }
    for hashed in [
        "/app/nsh.3ba3676485.wasm",
        "/app/browser.51da39d2f0/dom.js",
        "/app/assets/kx.4f9c2b7d0e1a3c5b7d9f1e3a5c7b9d1f3e5a7c9b1d3f5e7a9c1b3d5f7e9a1c3b.png",
    ] {
        assert_eq!(
            cache_of(hashed).await,
            "public, max-age=31536000, immutable",
            "{hashed}"
        );
    }
}
