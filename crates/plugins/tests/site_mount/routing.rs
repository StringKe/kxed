use super::support::*;
use axum::http::{Method, StatusCode};
use axum::routing::{get, post};
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::site_mount::{AppCtxSiteMount, SiteMountArtifact, SiteMountRegistry};

const INDEX: &[u8] = b"<!doctype html><html><body><!--ws:state--></body></html>";
const EN_INDEX: &[u8] = b"<!doctype html><html><body>en</body></html>";
const NOT_FOUND: &[u8] = b"<!doctype html><html><body>missing</body></html>";
const SCRIPT: &[u8] = b"console.log('site');";
const STYLE: &[u8] = b"body{color:black}";

fn demo_files() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("index.html", INDEX),
        ("en/index.html", EN_INDEX),
        ("404.html", NOT_FOUND),
        ("assets/app-abc123.js", SCRIPT),
        ("assets/app-abc123.css", STYLE),
    ]
}

fn artifact(prefix: &str, version: &str) -> SiteMountArtifact {
    SiteMountArtifact::new(prefix, version).expect("valid artifact")
}

#[tokio::test]
async fn host_routes_index_assets_and_not_found_page() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/demo", "v1", &demo_files()).await;
    let registry = SiteMountRegistry::new();
    registry
        .set("demo.test", artifact("sites/demo", "v1"))
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), axum::Router::new()).await;
    let http = running.http().unwrap();

    let (status, headers, body) = send(&http, Method::GET, "/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, "content-type"), "text/html; charset=utf-8");
    assert_eq!(header(&headers, "cache-control"), "no-cache");
    assert_eq!(
        header(&headers, "etag"),
        format!("\"{}\"", sha256_hex(INDEX))
    );
    assert_eq!(header(&headers, "x-content-type-options"), "nosniff");
    assert_eq!(header(&headers, "accept-ranges"), "bytes");
    assert_eq!(
        header(&headers, "content-length"),
        INDEX.len().to_string().as_str()
    );
    assert_eq!(body, INDEX);

    let (status, _, body) = send(&http, Method::GET, "/en/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, EN_INDEX);
    let (status, _, body) = send(&http, Method::GET, "/en", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, EN_INDEX);

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/app-abc123.js",
        Some("demo.test"),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        header(&headers, "content-type"),
        "text/javascript; charset=utf-8"
    );
    assert_eq!(
        header(&headers, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    assert_eq!(
        header(&headers, "etag"),
        format!("\"{}\"", sha256_hex(SCRIPT))
    );
    assert_eq!(body, SCRIPT);

    let (status, headers, _) = send(
        &http,
        Method::GET,
        "/assets/app-abc123.css",
        Some("demo.test"),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, "content-type"), "text/css; charset=utf-8");

    let (status, headers, body) =
        send(&http, Method::GET, "/missing", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(header(&headers, "content-type"), "text/html; charset=utf-8");
    assert_eq!(header(&headers, "cache-control"), "no-cache");
    assert_eq!(
        header(&headers, "etag"),
        format!("\"{}\"", sha256_hex(NOT_FOUND))
    );
    assert_eq!(body, NOT_FOUND);

    let (status, headers, body) = send(&http, Method::HEAD, "/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        header(&headers, "content-length"),
        INDEX.len().to_string().as_str()
    );
    assert_eq!(
        header(&headers, "etag"),
        format!("\"{}\"", sha256_hex(INDEX))
    );
    assert!(body.is_empty());

    let (status, _, body) = send(&http, Method::GET, "/", Some("DEMO.TEST.:8080"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, INDEX);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn unknown_host_and_isolated_hosts_switch_versions_immediately() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/a", "v1", &[("index.html", b"a-v1")]).await;
    put_site(&stores, "sites/a", "v2", &[("index.html", b"a-v2")]).await;
    put_site(&stores, "sites/b", "v1", &[("index.html", b"b-v1")]).await;
    let registry = SiteMountRegistry::new();
    registry.set("a.test", artifact("sites/a", "v1")).unwrap();
    registry.set("b.test", artifact("sites/b", "v1")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), axum::Router::new()).await;
    let http = running.http().unwrap();

    let (status, _, body) = send(&http, Method::GET, "/", Some("a.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"a-v1");
    let (status, _, body) = send(&http, Method::GET, "/", Some("b.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"b-v1");

    let (status, _, body) = send(&http, Method::GET, "/", Some("unknown.test"), &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "not_found");

    registry.set("a.test", artifact("sites/a", "v2")).unwrap();
    let (status, _, body) = send(&http, Method::GET, "/", Some("a.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"a-v2");
    let (status, _, body) = send(&http, Method::GET, "/", Some("b.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"b-v1");

    registry.set("a.test", artifact("sites/a", "v1")).unwrap();
    let (status, _, body) = send(&http, Method::GET, "/", Some("a.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"a-v1");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn fallback_host_serves_unknown_hosts() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/demo", "v1", &demo_files()).await;
    let registry = SiteMountRegistry::new();
    registry
        .set("fallback.test", artifact("sites/demo", "v1"))
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot_with_config(
        stores,
        site_plugin(&registry, &cache),
        &[("site_mount.fallback_host", "fallback.test")],
        axum::Router::new(),
    )
    .await
    .unwrap();
    let http = running.http().unwrap();

    let (status, _, body) = send(&http, Method::GET, "/en/", Some("other.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, EN_INDEX);
    let (status, _, body) = send(&http, Method::GET, "/", Some("other.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, INDEX);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn assets_load_lazily_into_the_disk_cache_and_tampered_cache_is_repaired() {
    let (stores, _store_dir) = local_stores();
    let registry = SiteMountRegistry::new();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(
        stores.clone(),
        site_plugin(&registry, &cache),
        axum::Router::new(),
    )
    .await;
    let http = running.http().unwrap();

    put_site(&stores, "sites/demo", "v1", &demo_files()).await;
    registry
        .set("demo.test", artifact("sites/demo", "v1"))
        .unwrap();
    let (status, _, body) = send(
        &http,
        Method::GET,
        "/assets/app-abc123.js",
        Some("demo.test"),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, SCRIPT);

    let cached = cache
        .path()
        .join("cache")
        .join(sha256_hex(b"sites/demo/v1"))
        .join("files/assets/app-abc123.js");
    assert_eq!(tokio::fs::read(&cached).await.unwrap(), SCRIPT);

    tokio::fs::write(&cached, b"tampered cache").await.unwrap();
    let (status, _, body) = send(
        &http,
        Method::GET,
        "/assets/app-abc123.js",
        Some("demo.test"),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, SCRIPT);
    assert_eq!(tokio::fs::read(&cached).await.unwrap(), SCRIPT);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn checksum_mismatch_and_broken_manifests_are_rejected() {
    let (stores, _store_dir) = local_stores();
    put_raw_manifest(
        &stores,
        "sites/bad",
        "v1",
        br#"{"files":{"index.html":"0000000000000000000000000000000000000000000000000000000000000000"}}"#,
    )
    .await;
    put_object(&stores, "sites/bad/v1/index.html", b"wrong bytes").await;
    put_site(&stores, "sites/ok", "v1", &[("index.html", b"ok")]).await;
    put_raw_manifest(
        &stores,
        "sites/list",
        "v1",
        br#"{"files":{"index.html":"0000000000000000000000000000000000000000000000000000000000000000"}}"#,
    )
    .await;
    put_raw_manifest(&stores, "sites/broken", "v1", b"not json").await;
    let registry = SiteMountRegistry::new();
    registry
        .set("bad.test", artifact("sites/bad", "v1"))
        .unwrap();
    registry
        .set("broken.test", artifact("sites/broken", "v1"))
        .unwrap();
    registry
        .set("missing.test", artifact("sites/missing", "v1"))
        .unwrap();
    registry
        .set("list.test", artifact("sites/list", "v1"))
        .unwrap();
    registry.set("ok.test", artifact("sites/ok", "v1")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), axum::Router::new()).await;
    let http = running.http().unwrap();

    let (status, _, body) = send(&http, Method::GET, "/", Some("bad.test"), &[]).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(&body), "invalid_checksum");
    assert!(!body.starts_with(b"wrong bytes"));
    let bad_cache = cache
        .path()
        .join("cache")
        .join(sha256_hex(b"sites/bad/v1"))
        .join("files/index.html");
    assert!(!bad_cache.exists());

    let (status, _, body) = send(&http, Method::GET, "/", Some("broken.test"), &[]).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(&body), "invalid_release");

    let (status, _, body) = send(&http, Method::GET, "/", Some("missing.test"), &[]).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(&body), "invalid_release");

    let (status, _, body) = send(&http, Method::GET, "/", Some("list.test"), &[]).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(&body), "invalid_release");

    let (status, _, body) = send(&http, Method::GET, "/", Some("ok.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"ok");

    let (status, _, body) = send(&http, Method::GET, "/missing", Some("ok.test"), &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "not_found");
    running.shutdown().await.unwrap();
}

async fn switch_version(
    ctx: AppCtx,
    axum::extract::Path(version): axum::extract::Path<String>,
) -> Result<StatusCode, AppErr> {
    let artifact = SiteMountArtifact::new("sites/a", version)
        .map_err(|error| AppErr::bad_request(error.to_string()))?;
    ctx.site_mount()?
        .set("a.test", artifact)
        .map_err(|error| AppErr::bad_request(error.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

#[tokio::test]
async fn ctx_switches_version_and_app_routes_take_precedence() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/a", "v1", &[("index.html", b"a-v1")]).await;
    put_site(&stores, "sites/a", "v2", &[("index.html", b"a-v2")]).await;
    let registry = SiteMountRegistry::new();
    registry.set("a.test", artifact("sites/a", "v1")).unwrap();
    let app = axum::Router::new()
        .route("/switch/{version}", post(switch_version))
        .route("/health", get(|| async { "healthy" }));
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), app).await;
    let http = running.http().unwrap();

    let (status, _, body) = send(&http, Method::GET, "/health", Some("a.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"healthy");

    let (status, _, body) = send(&http, Method::GET, "/", Some("a.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"a-v1");

    let (status, _, _) = send(&http, Method::POST, "/switch/v2", Some("a.test"), &[]).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _, body) = send(&http, Method::GET, "/", Some("a.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"a-v2");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn gone_host_answers_410_without_fallback_and_set_brings_it_back() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/demo", "v1", &demo_files()).await;
    let registry = SiteMountRegistry::new();
    registry
        .set("demo.test", artifact("sites/demo", "v1"))
        .unwrap();
    registry
        .set("fallback.test", artifact("sites/demo", "v1"))
        .unwrap();
    registry.set_fallback_host(Some("fallback.test")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), axum::Router::new()).await;
    let http = running.http().unwrap();

    registry.set_gone("Demo.Test").unwrap();
    assert!(registry.is_gone("demo.test"));
    assert_eq!(registry.get("demo.test"), None);
    assert!(registry.hosts().contains(&"demo.test".to_owned()));
    for (method, path) in [
        (Method::GET, "/"),
        (Method::GET, "/assets/app-abc123.js"),
        (Method::HEAD, "/en/"),
    ] {
        let (status, _, body) = send(&http, method.clone(), path, Some("demo.test"), &[]).await;
        assert_eq!(status, StatusCode::GONE, "{method} {path}");
        if method == Method::GET {
            assert_eq!(error_code(&body), "site_mount_closed");
        }
    }
    let (status, _, _) = send(&http, Method::GET, "/", Some("other.test"), &[]).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "unregistered host still uses the fallback"
    );

    registry
        .set("demo.test", artifact("sites/demo", "v1"))
        .unwrap();
    assert!(!registry.is_gone("demo.test"));
    let (status, _, body) = send(&http, Method::GET, "/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, INDEX);

    registry.set_gone("demo.test").unwrap();
    assert_eq!(registry.remove("demo.test"), None);
    let (status, _, _) = send(&http, Method::GET, "/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK, "removed host falls back again");
    running.shutdown().await.expect("shutdown");
}
