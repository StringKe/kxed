#![cfg(all(feature = "static-files", feature = "templates", feature = "testing"))]

use kxed::http::pwa::{service_worker_response, ManifestIcon, WebManifest};
use kxed::plugins::templates::{AppCtxTemplates, Rendered, TemplatesPlugin};
use kxed::prelude::*;
use kxed::testing::TestApp;

async fn page(ctx: AppCtx) -> std::result::Result<Rendered, AppErr> {
    ctx.render_template("page.html", ())
}

#[tokio::test]
async fn static_asset_fingerprinting_templates_asset_url_and_pwa_work_end_to_end() {
    let static_dir = tempfile::tempdir().expect("static dir");
    std::fs::write(static_dir.path().join("app.css"), "body { color: #222; }").unwrap();

    let config = kxed::testing::config()
        .with_override(
            "static_files.mounts",
            serde_json::json!([{
                "route": "/static",
                "dir": static_dir.path().display().to_string(),
                "cache_control": "public, max-age=3600"
            }]),
        )
        .expect("static_files override");

    let manifest = WebManifest::new("Kxed PWA")
        .short_name("Kxed")
        .start_url("/")
        .display("standalone")
        .theme_color("#111827")
        .icon(
            ManifestIcon::new("/static/icon-192.png")
                .sizes("192x192")
                .media_type("image/png"),
        );

    let app = App::new()
        .config(config)
        .plugin(TemplatesPlugin::new().with_embedded(&[(
            "page.html",
            "{{ asset_url('/static/app.css') }}|{{ asset_url('/static/absent.js') }}",
        )]))
        .routes(move |router| {
            let manifest = manifest.clone();
            router
                .route("/page", get(page))
                .route(
                    "/manifest.webmanifest",
                    get(move || async move { manifest.clone() }),
                )
                .route(
                    "/sw.js",
                    get(|| async { service_worker_response("self.skipWaiting();", Some("/")) }),
                );
        });

    let test_app = TestApp::start(app).await.expect("start app");

    let page_res = test_app.get("/page").await;
    page_res.assert_status(200);
    let expected_hash = &blake3::hash(b"body { color: #222; }").to_hex()[..8];
    let fingerprinted_url = format!("/static/app.css?h={expected_hash}");
    let expected_escaped = fingerprinted_url.replace('/', "&#x2f;");
    assert_eq!(
        page_res.text(),
        format!("{expected_escaped}|&#x2f;static&#x2f;absent.js")
    );

    let immutable_res = test_app.get(&fingerprinted_url).await;
    immutable_res.assert_status(200);
    immutable_res.assert_header("cache-control", "public, max-age=31536000, immutable");

    let plain_res = test_app.get("/static/app.css").await;
    plain_res.assert_status(200);
    plain_res.assert_header("cache-control", "public, max-age=3600");

    let wrong_res = test_app.get("/static/app.css?h=00000000").await;
    wrong_res.assert_status(200);
    wrong_res.assert_header("cache-control", "public, max-age=3600");

    let manifest_res = test_app.get("/manifest.webmanifest").await;
    manifest_res.assert_status(200);
    manifest_res.assert_header("content-type", "application/manifest+json; charset=utf-8");
    manifest_res.assert_header("cache-control", "no-cache");
    let etag = manifest_res
        .header("etag")
        .expect("manifest etag")
        .to_owned();
    assert!(etag.starts_with("W/\""), "{etag}");

    let not_modified = test_app
        .get("/manifest.webmanifest")
        .header("if-none-match", &etag)
        .await;
    not_modified.assert_status(304);

    let sw_res = test_app.get("/sw.js").await;
    sw_res.assert_status(200);
    sw_res.assert_header("content-type", "application/javascript; charset=utf-8");
    sw_res.assert_header("cache-control", "no-cache");
    sw_res.assert_header("service-worker-allowed", "/");
    assert_eq!(sw_res.text(), "self.skipWaiting();");

    test_app.shutdown().await.expect("shutdown");
}
