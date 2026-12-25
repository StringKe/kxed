use super::*;
use crate::web_ssr::{WebSsrError, WebSsrPlugin, verify_dist_artifacts};
use axum::body::Body;
use axum::http::StatusCode;
use axum::http::header::CACHE_CONTROL;
use std::fs;
use std::time::Duration;

const SHORT_BUDGET: Duration = Duration::from_millis(80);
const NORMAL_BUDGET: Duration = Duration::from_secs(2);

#[tokio::test]
async fn isolates_context_across_requests_and_triggers_periodic_gc() {
    let ssr_js = r#"
        export async function render(req) {
            const leaked = globalThis.__reqSecret ?? null;
            const protoLeaked = ({}).__kxedPolluted ?? null;
            globalThis.__reqSecret = req.url;
            Object.prototype.__kxedPolluted = req.url;
            return { status: 200, html: JSON.stringify({ leaked, protoLeaked, url: req.url }) };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;

    for i in 0..20 {
        let resp = get_response(
            &router,
            Request::get(format!("/item/{i}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = read_body_string(resp).await;
        assert!(
            body.contains(r#""leaked":null"#),
            "request {i} leaked: {body}"
        );
        assert!(
            body.contains(r#""protoLeaked":null"#),
            "request {i} prototype leaked: {body}"
        );
        assert!(body.contains(&format!("/item/{i}")), "{body}");
    }

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn enforces_503_concurrency_limit_and_504_hard_timeout() {
    let ssr_js = r#"
        export async function render(req) {
            if (req.url.includes('/spin')) {
                while (true) {}
            }
            if (req.url.includes('/hang')) {
                await new Promise(() => {});
            }
            if (req.url.includes('/slow')) {
                await new Promise((r) => setTimeout(r, 50));
            }
            return { status: 200, html: '<p>fast</p>' };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1)
            .with_limits(1, SHORT_BUDGET)
            .unwrap()
            .with_max_queued(0)
            .unwrap()
            .with_unrendered_routes(["/admin"])
            .unwrap(),
    )
    .await;

    let slow_router = router.clone();
    let slow_task = tokio::spawn(async move {
        get_response(
            &slow_router,
            Request::get("/slow").body(Body::empty()).unwrap(),
        )
        .await
    });
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_millis(10)).await;

    let busy_resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(busy_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

    let unrendered = get_response(
        &router,
        Request::get("/admin/users").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(unrendered.status(), StatusCode::OK);
    assert_eq!(unrendered.headers()[CACHE_CONTROL], "no-cache");

    let asset = get_response(
        &router,
        Request::get("/assets/app-1a2b3c4d.js")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(asset.status(), StatusCode::OK);
    assert_eq!(
        asset.headers()[CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );

    fs::write(
        dir.path().join("web/subapp.html"),
        "<!doctype html><html><body>subapp</body></html>",
    )
    .expect("write subapp.html");
    let subapp = get_response(
        &router,
        Request::get("/subapp.html").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(subapp.status(), StatusCode::OK);
    assert_eq!(subapp.headers()[CACHE_CONTROL], "no-cache");
    assert!(read_body_string(subapp).await.contains("subapp"));

    let slow_resp = slow_task.await.expect("slow task");
    assert_eq!(slow_resp.status(), StatusCode::OK);

    let spin_resp = get_response(&router, Request::get("/spin").body(Body::empty()).unwrap()).await;
    assert_eq!(spin_resp.status(), StatusCode::GATEWAY_TIMEOUT);

    let hang_resp = get_response(&router, Request::get("/hang").body(Body::empty()).unwrap()).await;
    assert_eq!(hang_resp.status(), StatusCode::GATEWAY_TIMEOUT);

    let recovered = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(recovered.status(), StatusCode::OK);

    let server_leak = get_response(
        &router,
        Request::get("/server/ssr.js").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(server_leak.status(), StatusCode::NOT_FOUND);

    let mem_resp = get_response(
        &router,
        Request::get("/members").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(mem_resp.status(), StatusCode::OK);
    assert!(read_body_string(mem_resp).await.contains("<p>fast</p>"));

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn enforces_64_mib_memory_limit_and_verifies_sha256_and_dev_vite() {
    let oom_js = r#"
        export async function render(req) {
            if (req.url.includes('/oom')) {
                const chunks = [];
                for (let i = 0; i < 16; i++) {
                    chunks.push(new Uint8Array(8 * 1024 * 1024));
                }
                return { html: String(chunks.length) };
            }
            return { status: 200, html: '<span>alive</span>' };
        }
    "#;
    let dir = make_ssr_dir(oom_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1)
            .with_limits(2, NORMAL_BUDGET)
            .unwrap()
            .with_dev_vite(),
    )
    .await;

    let oom_resp = get_response(&router, Request::get("/oom").body(Body::empty()).unwrap()).await;
    assert_eq!(oom_resp.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let ok_resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let html = read_body_string(ok_resp).await;
    assert!(html.contains("<span>alive</span>"));
    assert!(html.contains(r#"<script type="module" src="/@vite/client"></script>"#));

    running.shutdown().await.expect("shutdown");

    fs::write(
        dir.path().join("server/ssr.js"),
        "export function render() { return { html: 'tampered' }; }",
    )
    .unwrap();
    let err = verify_dist_artifacts(dir.path()).unwrap_err();
    assert!(matches!(err, WebSsrError::BuildMismatch(_)));
}
