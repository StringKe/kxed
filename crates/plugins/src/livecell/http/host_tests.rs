//! `LivecellPlugin::with_host` / `with_hosts` 域名隔离、主路由回退与全局挂载回归测试。

use super::normalize_host;
use crate::livecell::LivecellPlugin;
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::header::{ACCEPT, CONTENT_SECURITY_POLICY, HOST, LOCATION};
use kxed_core::http::router::{get, post};
use kxed_core::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_livecell::{ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx, RenderSsr};
use serde_json::json;

struct AdminHome;

impl LiveComponent for AdminHome {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "fly-admin-root"
    }
}

async fn send_get(
    router: &Router,
    path: &str,
    host: Option<&str>,
) -> (StatusCode, kxed_core::http::HeaderMap, String) {
    let mut req = Request::get(path).header(ACCEPT, "text/html");
    if let Some(host) = host {
        req = req.header(HOST, host);
    }
    let response = router
        .clone()
        .call_oneshot(req.body(Body::empty()).unwrap())
        .await;
    let status = response.status();
    let headers = response.headers().clone();
    let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

async fn get_path(router: &Router, path: &str, host: Option<&str>) -> (StatusCode, String) {
    let (status, _, body) = send_get(router, path, host).await;
    (status, body)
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
async fn with_hosts_isolates_livecell_from_public_host_and_falls_back_to_main_router() {
    let livecell = LivecellPlugin::new()
        .with_hosts(["admin.example.com", "127.0.0.1", "localhost"])
        .with_host("::1")
        .page("/", || AdminHome)
        .unwrap();
    let main_router = Router::new()
        .route("/", get(|| async { "www-front-root" }))
        .route(
            "/admin",
            get(|| async { (StatusCode::MOVED_PERMANENTLY, [(LOCATION, "/")]) }),
        )
        .route(
            "/admin/users",
            get(|| async { (StatusCode::MOVED_PERMANENTLY, [(LOCATION, "/users")]) }),
        )
        .route("/api/ping", get(|| async { "pong" }))
        .route(
            "/api/admin/echo",
            post(|body: String| async move { format!("echo:{body}") }),
        );
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(main_router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    // 非后台域名命中主路由根路径，且不可触达 Livecell 资产与端点。
    let (status, body) = get_path(&router, "/", Some("www.example.com")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "www-front-root");
    let (status, _) = get_path(&router, "/_livecell/runtime.js", Some("www.example.com")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = get_path(&router, "/_livecell", Some("www.example.com")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let json: serde_json::Value = serde_json::from_str(&body).expect("404 AppErr JSON body");
    assert!(json["message"].as_str().is_some_and(|m| !m.is_empty()));

    // 多个后台域名（含大小写、端口、尾点、本地回环与 IPv6）均命中 Livecell 根路径与资产，
    // 未命中 Livecell 的路径（/admin* 301、/api/*）回退主路由且不被 Livecell CSP 污染。
    for host in [
        "admin.example.com",
        "ADMIN.EXAMPLE.COM:8443",
        "admin.example.com.",
        "127.0.0.1:8080",
        "localhost:3000",
        "[::1]:8080",
    ] {
        let (status, headers, body) = send_get(&router, "/", Some(host)).await;
        assert_eq!(status, StatusCode::OK, "host={host}");
        assert!(body.contains("fly-admin-root"), "host={host}: {body}");
        assert!(
            headers.contains_key(CONTENT_SECURITY_POLICY),
            "Livecell page must carry CSP on host={host}"
        );

        let (status, headers, _) = send_get(&router, "/admin/users", Some(host)).await;
        assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "host={host}");
        assert_eq!(
            headers.get(LOCATION).and_then(|v| v.to_str().ok()),
            Some("/users"),
            "host={host}"
        );
        assert!(
            !headers.contains_key(CONTENT_SECURITY_POLICY),
            "fallback route must not inherit Livecell CSP on host={host}"
        );

        let (status, body) = get_path(&router, "/api/ping", Some(host)).await;
        assert_eq!(
            (status, body.as_str()),
            (StatusCode::OK, "pong"),
            "host={host}"
        );

        let post_req = Request::post("/api/admin/echo")
            .header(HOST, host)
            .body(Body::from("hello"))
            .unwrap();
        let post_resp = router.clone().call_oneshot(post_req).await;
        assert_eq!(post_resp.status(), StatusCode::OK, "host={host}");
        let post_body = kxed_core::http::body::to_bytes(post_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&post_body),
            "echo:hello",
            "host={host}"
        );
    }
    let (status, _) = get_path(&router, "/_livecell/runtime.js", Some("admin.example.com")).await;
    assert_eq!(status, StatusCode::OK);
    // 后台域上未在主路由与 Livecell 注册的路径返回 404。
    let (status, _) = get_path(&router, "/missing", Some("admin.example.com")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 畸形与重复 Host 头统一返回 400。
    let malformed = router
        .clone()
        .call_oneshot(
            Request::get("/")
                .header(HOST, "bad host")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

    let duplicate = router
        .clone()
        .call_oneshot(
            Request::get("/")
                .header(HOST, "admin.example.com")
                .header(HOST, "www.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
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

    let multi = LivecellPlugin::new().with_hosts(["127.0.0.1", "*.example.com"]);
    let result = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(multi)
        .boot_http(Router::new(), None)
        .await;
    assert!(result.is_err());
}

/// 后台域名的页面在 fallback 之后才匹配，准入层要能读到它的路由模板，否则访问日志与慢 poll 只剩 `unmatched`。
#[tokio::test]
async fn pages_behind_hosts_report_their_route_template_to_admission() {
    let livecell = LivecellPlugin::new()
        .with_hosts(["admin.example.com"])
        .page("/", || AdminHome)
        .unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(
            Router::new().route("/api/{name}", get(|| async { "pong" })),
            None,
        )
        .await
        .unwrap();
    let router = running.http().unwrap();
    for (host, path, expected) in [
        ("admin.example.com", "/", Some("/")),
        ("admin.example.com", "/api/ping", Some("/api/{name}")),
        ("www.example.com", "/api/ping", Some("/api/{name}")),
        ("www.example.com", "/missing", None),
    ] {
        let slot = kxed_core::MatchedRouteSlot::default();
        let request = kxed_core::http::Request::builder()
            .uri(path)
            .header(kxed_core::http::header::HOST, host)
            .extension(slot.clone())
            .body(kxed_core::http::body::Body::empty())
            .unwrap();
        router.call_oneshot(request).await;
        let route = slot
            .get()
            .map(kxed_core::http::extract::MatchedPath::as_str);
        assert_eq!(route, expected, "{host}{path}");
    }
    running.shutdown().await.unwrap();
}
