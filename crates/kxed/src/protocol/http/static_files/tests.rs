use super::spa;
use crate::runtime::StaticSpa;
use axum::body::{to_bytes, Body};
use axum::http::header::{ACCEPT, HOST, LOCATION};
use axum::http::{HeaderValue, Request, StatusCode};
use axum::Router as AxumRouter;
use std::path::Path;
use tower_service::Service;

fn spa_config(dir: &Path, host: Option<&str>, route: &str) -> StaticSpa {
    StaticSpa {
        source: "static_files.spas[0]".to_owned(),
        route: route.to_owned(),
        host: host.map(str::to_owned),
        dir: dir.to_path_buf(),
        index: "index.html".into(),
        assets_prefix: "/assets".to_owned(),
        api_prefixes: vec!["/api".to_owned()],
        csp: HeaderValue::from_static("default-src 'self'"),
        precompressed_gzip: false,
        precompressed_br: false,
        precompressed_zstd: false,
        clean_urls: false,
        fallback_extensions: Vec::new(),
    }
}

async fn send(
    router: &mut AxumRouter,
    request: Request<Body>,
) -> (StatusCode, String, Option<String>) {
    let response = router.call(request).await.expect("infallible");
    let status = response.status();
    let location = response
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body = to_bytes(response.into_body(), 1024 * 64)
        .await
        .expect("read body");
    (
        status,
        String::from_utf8_lossy(&body).into_owned(),
        location,
    )
}

/// P2-01：异常 Host 返回 400 Bad Request，不静默回落默认 SPA；正常 Host 按精确匹配与默认组路由。
#[tokio::test]
async fn spa_rejects_malformed_host_with_400_instead_of_falling_back_to_default_spa() {
    let default_dir = tempfile::tempdir().expect("default dir");
    let admin_dir = tempfile::tempdir().expect("admin dir");
    std::fs::write(default_dir.path().join("index.html"), "default-spa").unwrap();
    std::fs::write(admin_dir.path().join("index.html"), "admin-spa").unwrap();

    let mut router = spa::mount(
        AxumRouter::new(),
        &[
            spa_config(default_dir.path(), None, "/"),
            spa_config(admin_dir.path(), Some("admin.example.com"), "/"),
        ],
    )
    .expect("mount spas");

    // 畸形 Host（非法端口/空格）必须返 400，不得落入默认 SPA。
    let malformed = Request::builder()
        .uri("/dashboard")
        .header(HOST, "bad host:abc")
        .header(ACCEPT, "text/html")
        .body(Body::empty())
        .unwrap();
    let (status, _, _) = send(&mut router, malformed).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 多个 Host 头同样返 400。
    let duplicate = Request::builder()
        .uri("/dashboard")
        .header(HOST, "a.example.com")
        .header(HOST, "b.example.com")
        .header(ACCEPT, "text/html")
        .body(Body::empty())
        .unwrap();
    let (status, _, _) = send(&mut router, duplicate).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 正常具名 Host 命中对应 SPA。
    let admin = Request::builder()
        .uri("/dashboard")
        .header(HOST, "admin.example.com")
        .header(ACCEPT, "text/html")
        .body(Body::empty())
        .unwrap();
    let (status, body, _) = send(&mut router, admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "admin-spa");

    // 正常其他 Host 与无 Host 命中默认 SPA。
    for host in [Some("other.example.com"), None] {
        let mut builder = Request::builder()
            .uri("/dashboard")
            .header(ACCEPT, "text/html");
        if let Some(host) = host {
            builder = builder.header(HOST, host);
        }
        let (status, body, _) = send(&mut router, builder.body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "default-spa");
    }
}

/// P2-09：SPA `accepts_html` 复用 `kxed_core::accepts_html`，拒绝子串误命中并保留正常 HTML 协商。
#[tokio::test]
async fn spa_accepts_html_matches_exact_media_type_and_rejects_substring_spoofs() {
    let root_dir = tempfile::tempdir().expect("root dir");
    let sub_dir = tempfile::tempdir().expect("sub dir");
    std::fs::write(root_dir.path().join("index.html"), "root-spa").unwrap();
    std::fs::write(sub_dir.path().join("index.html"), "sub-spa").unwrap();

    let mut router = spa::mount(
        AxumRouter::new(),
        &[
            spa_config(root_dir.path(), None, "/"),
            spa_config(sub_dir.path(), None, "/app"),
        ],
    )
    .expect("mount spas");

    // 反例：带子串 `text/html` 的非 HTML Accept 头不得触发 200 fallback 或 308 尾斜杠跳转。
    for bad_accept in ["text/htmlx", r#"application/json; x="text/html""#] {
        let missing = Request::builder()
            .uri("/missing")
            .header(ACCEPT, bad_accept)
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = send(&mut router, missing).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "fallback for {bad_accept}");

        let sub = Request::builder()
            .uri("/app")
            .header(ACCEPT, bad_accept)
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = send(&mut router, sub).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "redirect for {bad_accept}");
    }

    // 正常对照：标准 `text/html` 媒体类型命中 fallback 与 308 补尾斜杠。
    let html_missing = Request::builder()
        .uri("/missing")
        .header(ACCEPT, "text/html, application/xhtml+xml;q=0.9")
        .body(Body::empty())
        .unwrap();
    let (status, body, _) = send(&mut router, html_missing).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "root-spa");

    let html_sub = Request::builder()
        .uri("/app")
        .header(ACCEPT, "text/html")
        .body(Body::empty())
        .unwrap();
    let (status, _, location) = send(&mut router, html_sub).await;
    assert_eq!(status, StatusCode::PERMANENT_REDIRECT);
    assert_eq!(location.as_deref(), Some("/app/"));
}
