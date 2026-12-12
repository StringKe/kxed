//! `LivecellPlugin::with_host` 域名隔离与全局挂载回归测试。

use super::normalize_host;
use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::header::{ACCEPT, HOST};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx, RenderSink};
use serde_json::json;
use tower::ServiceExt;

struct AdminHome;

impl LiveComponent for AdminHome {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("fly-admin-root");
    }
}

async fn get_path(router: &Router, path: &str, host: Option<&str>) -> (StatusCode, String) {
    let mut req = Request::get(path).header(ACCEPT, "text/html");
    if let Some(host) = host {
        req = req.header(HOST, host);
    }
    let response = router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[test]
fn normalize_host_accepts_valid_hosts_and_rejects_invalid_ones() {
    assert_eq!(
        normalize_host("Admin.Example.COM").unwrap(),
        "admin.example.com"
    );
    assert_eq!(normalize_host("::1").unwrap(), "[::1]");
    assert_eq!(normalize_host("[::1]").unwrap(), "[::1]");

    for bad in [
        "",
        "admin.example.com:8080",
        "https://admin.example.com",
        "admin.example.com/path",
        "*.example.com",
        "bad host",
    ] {
        assert!(normalize_host(bad).is_err(), "should reject {bad:?}");
    }
}

#[tokio::test]
async fn with_host_isolates_root_and_assets_between_admin_and_frontend() {
    let livecell = LivecellPlugin::new()
        .with_host("admin.example.com")
        .page("/", || AdminHome)
        .unwrap();
    let frontend = Router::new()
        .route("/", get(|| async { "www-front-root" }))
        .route("/front-only", get(|| async { "front-only-page" }));
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(frontend, None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    // www.example.com/ 命中前台根路径，且不可触达 Livecell 资产路由或内部前缀。
    let (status, body) = get_path(&router, "/", Some("www.example.com")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "www-front-root");
    let (status, _) = get_path(&router, "/_livecell/runtime.js", Some("www.example.com")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get_path(&router, "/__kxed_livecell_host/", Some("www.example.com")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // admin.example.com/ 独占 Livecell 根路径，大小写、端口与尾点自动规范化。
    for host in [
        "admin.example.com",
        "ADMIN.EXAMPLE.COM:8443",
        "admin.example.com.",
    ] {
        let (status, body) = get_path(&router, "/", Some(host)).await;
        assert_eq!(status, StatusCode::OK, "host={host}");
        assert!(body.contains("fly-admin-root"), "host={host}: {body}");
    }
    let (status, _) = get_path(&router, "/_livecell/runtime.js", Some("admin.example.com")).await;
    assert_eq!(status, StatusCode::OK);

    // admin.example.com 不会回退到前台路由树。
    let (status, _) = get_path(&router, "/front-only", Some("admin.example.com")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 畸形与重复 Host 头统一返回 400。
    let malformed = router
        .clone()
        .oneshot(
            Request::get("/")
                .header(HOST, "bad host")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

    let duplicate = router
        .clone()
        .oneshot(
            Request::get("/")
                .header(HOST, "admin.example.com")
                .header(HOST, "www.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(duplicate.status(), StatusCode::BAD_REQUEST);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_host_keeps_global_mounting_behavior() {
    let livecell = LivecellPlugin::new().page("/panel", || AdminHome).unwrap();
    let frontend = Router::new().route("/", get(|| async { "www-front-root" }));
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(frontend, None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    for host in [None, Some("www.example.com"), Some("admin.example.com")] {
        let (status, body) = get_path(&router, "/panel", host).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("fly-admin-root"), "{body}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn invalid_with_host_fails_boot() {
    let livecell = LivecellPlugin::new().with_host("https://admin.example.com");
    let result = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await;
    assert!(result.is_err());
}
