//! `immutable` glob 决定长期缓存头，`navigation_accept_any` 决定 `Accept: */*` 与缺 `Accept` 的页面请求是否回落 `index`。

use super::spa;
use crate::server::StaticSpa;
use axum::body::{to_bytes, Body};
use axum::http::header::{ACCEPT, CACHE_CONTROL, CONTENT_SECURITY_POLICY};
use axum::http::{HeaderValue, Method, Request, StatusCode};
use axum::Router as AxumRouter;
use std::path::Path;
use tower_service::Service;

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'";

fn config(dir: &Path, immutable: &[&str], accept_any: bool) -> StaticSpa {
    StaticSpa {
        source: "static_files.spa".to_owned(),
        route: "/".to_owned(),
        host: None,
        dir: dir.to_path_buf(),
        index: "index.html".into(),
        immutable: immutable
            .iter()
            .map(|glob| glob::Pattern::new(glob).expect("glob"))
            .collect(),
        api_prefixes: vec!["/api".to_owned()],
        csp: HeaderValue::from_static(CSP),
        precompressed_gzip: false,
        precompressed_br: false,
        precompressed_zstd: false,
        clean_urls: false,
        fallback_extensions: Vec::new(),
        navigation_accept_any: accept_any,
    }
}

struct Reply {
    status: StatusCode,
    cache_control: Option<String>,
    csp: Option<String>,
    body: String,
}

async fn get(router: &mut AxumRouter, method: Method, uri: &str, accept: Option<&str>) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(accept) = accept {
        builder = builder.header(ACCEPT, accept);
    }
    let response = router
        .call(builder.body(Body::empty()).unwrap())
        .await
        .expect("infallible");
    let header = |name| {
        response
            .headers()
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
            .map(str::to_owned)
    };
    let (status, cache_control, csp) = (
        response.status(),
        header(CACHE_CONTROL),
        header(CONTENT_SECURITY_POLICY),
    );
    let body = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("read body");
    Reply {
        status,
        cache_control,
        csp,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

fn site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("spa dir");
    let root = dir.path();
    for (path, body) in [
        ("index.html", "index"),
        ("app.64eaa5b45c.js", "app"),
        ("plain.js", "plain"),
        ("browser.51da39d2f0/loader.js", "loader"),
        ("nested/app.64eaa5b45c.js", "nested"),
        ("assets/logo.png", "logo"),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, body).unwrap();
    }
    dir
}

#[tokio::test]
async fn immutable_globs_pick_long_cache_files_and_keep_the_rest_revalidated() {
    let dir = site();
    let spa = config(dir.path(), &["assets/**", "browser.*/**", "*.*.js"], false);
    let mut router = spa::mount(AxumRouter::new(), &[spa]).expect("mount spa");
    for uri in [
        "/app.64eaa5b45c.js",
        "/browser.51da39d2f0/loader.js",
        "/assets/logo.png",
    ] {
        let reply = get(&mut router, Method::GET, uri, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}");
        assert_eq!(reply.cache_control.as_deref(), Some(IMMUTABLE), "{uri}");
        assert_eq!(reply.csp.as_deref(), Some(CSP), "{uri}");
    }
    // `*` 不跨目录，入口与未列出的文件照旧每次重验证。
    for uri in ["/nested/app.64eaa5b45c.js", "/plain.js", "/index.html"] {
        let reply = get(&mut router, Method::GET, uri, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}");
        assert_eq!(reply.cache_control.as_deref(), Some("no-cache"), "{uri}");
    }
    let missing = get(&mut router, Method::GET, "/app.0000000000.js", None).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn accept_any_navigation_serves_index_for_page_paths_only() {
    let dir = site();
    let mut router =
        spa::mount(AxumRouter::new(), &[config(dir.path(), &[], true)]).expect("mount spa");
    for (method, uri, accept) in [
        (Method::GET, "/", Some("*/*")),
        (Method::GET, "/", None),
        (Method::HEAD, "/", None),
        (Method::GET, "/promo/landing", Some("image/webp, */*;q=0.8")),
        (Method::GET, "/promo/landing", Some("text/html")),
    ] {
        let reply = get(&mut router, method.clone(), uri, accept).await;
        assert_eq!(reply.status, StatusCode::OK, "{method} {uri} {accept:?}");
        assert_eq!(reply.csp.as_deref(), Some(CSP), "{method} {uri}");
        assert_eq!(reply.cache_control.as_deref(), Some("no-cache"), "{uri}");
        if method == Method::GET {
            assert_eq!(reply.body, "index", "{uri} {accept:?}");
        }
    }
    for (uri, accept) in [
        ("/missing.js", Some("*/*")),
        ("/missing.js", None),
        ("/api/orders", Some("*/*")),
        ("/promo/landing", Some("application/json")),
    ] {
        let reply = get(&mut router, Method::GET, uri, accept).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri} {accept:?}");
    }
}

#[tokio::test]
async fn without_accept_any_only_html_requests_fall_back() {
    let dir = site();
    let mut router =
        spa::mount(AxumRouter::new(), &[config(dir.path(), &[], false)]).expect("mount spa");
    for accept in [Some("*/*"), None] {
        let reply = get(&mut router, Method::GET, "/", accept).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{accept:?}");
    }
    let html = get(&mut router, Method::GET, "/", Some("text/html")).await;
    assert_eq!(html.status, StatusCode::OK);
    assert_eq!(html.body, "index");
}
