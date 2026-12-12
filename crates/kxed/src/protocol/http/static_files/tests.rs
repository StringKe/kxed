use super::spa;
use crate::server::StaticSpa;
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
        immutable: vec![glob::Pattern::new("assets/**").expect("glob")],
        api_prefixes: vec!["/api".to_owned()],
        csp: HeaderValue::from_static("default-src 'self'"),
        precompressed_gzip: false,
        precompressed_br: false,
        precompressed_zstd: false,
        clean_urls: false,
        fallback_extensions: Vec::new(),
        navigation_accept_any: false,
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

#[test]
fn inject_spa_html_replaces_placeholders_falls_back_to_closing_head_and_escapes_script() {
    use super::{inject_spa_html, SPA_HEAD_PLACEHOLDER, SPA_STATE_PLACEHOLDER};
    use kxed_web_site::PageHead;

    let head = PageHead::new()
        .title("Doc <Page>")
        .canonical("https://example.test/docs");
    let state = serde_json::json!({
        "route": "/docs",
        "evil": "</script><script>alert(1)</script>&\u{2028}"
    });

    // 占位符替换路径。
    let with_placeholders =
        format!("<!doctype html><html><head>{SPA_HEAD_PLACEHOLDER}{SPA_STATE_PLACEHOLDER}</head><body></body></html>");
    let rendered = inject_spa_html(&with_placeholders, Some(&head), Some(&state));
    assert!(!rendered.contains(SPA_HEAD_PLACEHOLDER));
    assert!(!rendered.contains(SPA_STATE_PLACEHOLDER));
    assert!(rendered.contains("<title>Doc &lt;Page&gt;</title>"));
    assert!(rendered.contains("<script id=\"__KXED_STATE__\" type=\"application/json\">"));
    assert!(!rendered.contains("</script><script>alert(1)</script>"));
    assert!(rendered.contains("\\u003c/script\\u003e\\u003cscript\\u003e"));

    // 无占位符时安全插入到 `</head>` 之前（大小写不敏感）。
    let plain = "<!doctype html><html><HEAD><meta charset=\"utf-8\"></HEAD><body>ok</body></html>";
    let fallback = inject_spa_html(plain, Some(&head), Some(&state));
    let head_end = fallback.find("</HEAD>").expect("closing head");
    let title_pos = fallback.find("<title>Doc &lt;Page&gt;</title>").unwrap();
    let state_pos = fallback.find("__KXED_STATE__").unwrap();
    assert!(title_pos < head_end);
    assert!(state_pos < head_end);
}

#[tokio::test]
async fn spa_head_injector_emits_distinct_etags_per_route_and_revalidates_304() {
    use super::{SpaHeadInjector, SpaInjection, SPA_HEAD_PLACEHOLDER, SPA_STATE_PLACEHOLDER};
    use axum::http::header::{ETAG, IF_NONE_MATCH};
    use kxed_web_site::PageHead;

    let dir = tempfile::tempdir().expect("spa dir");
    std::fs::write(
        dir.path().join("index.html"),
        format!(
            "<!doctype html><html><head>{SPA_HEAD_PLACEHOLDER}{SPA_STATE_PLACEHOLDER}</head><body>app</body></html>"
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("robots.txt"), "User-agent: *\nAllow: /\n").unwrap();

    let injector = SpaHeadInjector::with_state(|req| match req.uri().path() {
        "/docs" => Some(
            SpaInjection::head(PageHead::new().title("Docs"))
                .with_state(serde_json::json!({ "page": "docs" })),
        ),
        "/pricing" => Some(
            SpaInjection::head(PageHead::new().title("Pricing"))
                .with_state(serde_json::json!({ "page": "pricing" })),
        ),
        _ => None,
    });

    let mut router = spa::mount(AxumRouter::new(), &[spa_config(dir.path(), None, "/")])
        .expect("mount spa")
        .layer(injector.layer());

    let req_docs = Request::builder()
        .uri("/docs")
        .header(ACCEPT, "text/html")
        .body(Body::empty())
        .unwrap();
    let res_docs = router.call(req_docs).await.unwrap();
    assert_eq!(res_docs.status(), StatusCode::OK);
    let etag_docs = res_docs.headers()[ETAG].to_str().unwrap().to_owned();
    let body_docs = to_bytes(res_docs.into_body(), 64 * 1024).await.unwrap();
    let text_docs = String::from_utf8_lossy(&body_docs);
    assert!(text_docs.contains("<title>Docs</title>"));
    assert!(text_docs.contains("\"page\":\"docs\""));

    let req_pricing = Request::builder()
        .uri("/pricing")
        .header(ACCEPT, "text/html")
        .body(Body::empty())
        .unwrap();
    let res_pricing = router.call(req_pricing).await.unwrap();
    assert_eq!(res_pricing.status(), StatusCode::OK);
    let etag_pricing = res_pricing.headers()[ETAG].to_str().unwrap().to_owned();
    assert_ne!(etag_docs, etag_pricing);

    // 携带匹配 ETag 命中 304 Not Modified。
    let req_304 = Request::builder()
        .uri("/docs")
        .header(ACCEPT, "text/html")
        .header(IF_NONE_MATCH, etag_docs.as_str())
        .body(Body::empty())
        .unwrap();
    let res_304 = router.call(req_304).await.unwrap();
    assert_eq!(res_304.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(res_304.headers()[ETAG], etag_docs.as_str());

    // 非 HTML 静态文件不受注入器影响。
    let req_robots = Request::builder()
        .uri("/robots.txt")
        .body(Body::empty())
        .unwrap();
    let (status, body, _) = send(&mut router, req_robots).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "User-agent: *\nAllow: /\n");
}

#[tokio::test]
async fn fingerprinted_static_assets_emit_immutable_cache_control_only_on_matching_hash() {
    use axum::http::header::CACHE_CONTROL;
    let dir = tempfile::tempdir().expect("static dir");
    std::fs::write(dir.path().join("app.css"), "body{margin:0}").unwrap();
    let mount = crate::server::StaticMount {
        route: "/static".to_owned(),
        dir: dir.path().to_path_buf(),
        cache_control: Some(HeaderValue::from_static("public, max-age=3600")),
        index_html: false,
        precompressed_gzip: false,
        precompressed_br: false,
        precompressed_zstd: false,
    };
    let (mut router, manifest) = super::mount(AxumRouter::new(), &[mount], &[]).expect("mount");
    let url = manifest.url("/static/app.css");
    assert!(url.starts_with("/static/app.css?h="), "{url}");

    let hit = Request::builder().uri(&url).body(Body::empty()).unwrap();
    let res_hit = router.call(hit).await.unwrap();
    assert_eq!(res_hit.status(), StatusCode::OK);
    assert_eq!(
        res_hit.headers()[CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );

    for uri in ["/static/app.css", "/static/app.css?h=00000000"] {
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let res = router.call(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()[CACHE_CONTROL],
            "public, max-age=3600",
            "{uri}"
        );
    }

    let miss = Request::builder()
        .uri("/static/missing.css?h=00000000")
        .body(Body::empty())
        .unwrap();
    let res_miss = router.call(miss).await.unwrap();
    assert_eq!(res_miss.status(), StatusCode::NOT_FOUND);
    assert_ne!(
        res_miss
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("public, max-age=31536000, immutable")
    );
}
