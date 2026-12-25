use crate::delivery::{BundleFormat, DeliveryHandle, MemoryDeliveryStore, NewBundleRelease};
use crate::nsh::{
    NewNshAppRelease, NshHandle, NshPlugin, NshRevocationList, NshSigningKey, NshWebConfig, http,
    verify_ed25519_signature, web,
};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use bytes::Bytes;
use kxed_core::plugin::{Plugin, PluginDeclaration};
use kxed_core::{ConfigLoader, ConfigRepository};
use std::collections::BTreeMap;
use std::sync::Arc;
use tower::ServiceExt;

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
            release_key_id: Some("nsh-key-7".to_owned()),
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

    let router = http::router(nsh.clone());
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

    // 经 NshHandle 按密钥吊销并验证 app release localized_notes 回退
    nsh.publish_revocation_list(NshRevocationList {
        app_id: "com.shared.nsh".to_owned(),
        sequence: 1,
        revoked_keys: vec!["nsh-key-7".to_owned()],
        revoked_packages: Vec::new(),
        updated_at_ms: 1_770_000_000_000,
    })
    .await
    .unwrap();
    assert!(
        nsh.latest_active_package("com.shared.nsh", "stable")
            .await
            .unwrap()
            .is_none()
    );

    let mut rel_notes = BTreeMap::new();
    rel_notes.insert("ja".to_owned(), "# リリース".to_owned());
    nsh.publish_app_release(NewNshAppRelease {
        app_id: "com.shared.nsh".to_owned(),
        channel: "stable".to_owned(),
        version: "1.1.0".to_owned(),
        build: 8,
        notes: None,
        localized_notes: rel_notes,
        platforms: BTreeMap::new(),
    })
    .await
    .unwrap();
    assert_eq!(
        nsh.localized_notes("com.shared.nsh", "stable", "ja")
            .await
            .unwrap()
            .as_deref(),
        Some("# リリース")
    );
}

#[test]
fn nsh_plugin_with_shared_delivery_declares_dependency_and_routes() {
    let mut decl = PluginDeclaration::default();
    let plugin = NshPlugin::new().with_shared_delivery();
    plugin.declare(&mut decl);

    let repo: ConfigRepository = ConfigLoader::testing().load().unwrap();
    let routes = plugin.routes(&repo).unwrap();
    assert!(
        routes
            .iter()
            .any(|r| r.path == "/_nsh/updates/{app_id}/{channel}/{file}")
    );
    assert!(
        routes
            .iter()
            .any(|r| r.path == "/_nsh/updates/{app_id}/{channel}/packs/{pack_id}/{file}")
    );
}

#[tokio::test]
async fn both_routes_serve_the_same_asset_without_a_database() {
    let plugin = NshPlugin::new().with_shared_delivery();
    #[cfg(feature = "nsh-sql")]
    let plugin = plugin.with_sql_store();
    let mut running = kxed_core::testing::PluginHarness::new()
        .plugin(plugin)
        .plugin(crate::delivery::DeliveryPlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let nsh = running.state::<NshHandle>().unwrap();
    let bytes = [0, 1, 255];
    nsh.store()
        .put_asset_blob("com.shared.nsh", "stable", "app.nshpkg", bytes.to_vec())
        .await
        .unwrap();
    let digest = crate::nsh::sha256_hex(&bytes);
    for prefix in ["/_nsh", "/_delivery"] {
        let url = format!("{prefix}/updates/com.shared.nsh/stable/assets/app.nshpkg");
        let response = running
            .http()
            .unwrap()
            .oneshot(Request::get(url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-content-sha256"], digest);
        let body = axum::body::to_bytes(response.into_body(), bytes.len())
            .await
            .unwrap();
        assert_eq!(body.as_ref(), bytes);
    }
    running.shutdown().await.unwrap();
}
