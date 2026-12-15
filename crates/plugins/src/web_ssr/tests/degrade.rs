use super::*;
use crate::web_ssr::WebSsrPlugin;
use axum::body::Body;
use axum::http::header::{ACCEPT, CACHE_CONTROL};
use axum::http::StatusCode;
use std::time::Duration;

const BUDGET: Duration = Duration::from_millis(80);
const HOLDER_HEAD_START: Duration = Duration::from_millis(10);

const SSR_JS: &str = r#"
    export async function render(req) {
        if (req.url.includes('/spin')) {
            while (true) {}
        }
        if (req.url.includes('/throw')) {
            throw new Error('render exploded');
        }
        if (req.url.includes('/slow')) {
            await new Promise((r) => setTimeout(r, 50));
        }
        return { status: 200, html: '<p>rendered</p>' };
    }
"#;

async fn boot(max_queued: usize) -> (TempDir, RunningPluginHarness, Router) {
    let dir = make_ssr_dir(SSR_JS);
    let plugin = WebSsrPlugin::new()
        .with_dir(dir.path())
        .with_origin("https://app.test")
        .with_pool_size(1)
        .with_limits(1, BUDGET)
        .unwrap()
        .with_max_queued(max_queued)
        .unwrap();
    let (running, router) = boot_web_ssr(plugin).await;
    (dir, running, router)
}

fn get(path: &str) -> Request<Body> {
    Request::get(path).body(Body::empty()).unwrap()
}

fn navigate(path: &str) -> Request<Body> {
    Request::get(path)
        .header(ACCEPT, "text/html,application/xhtml+xml")
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn a_full_renderer_queues_within_the_budget_and_rejects_past_the_queue_limit() {
    let (_dir, mut running, router) = boot(1).await;

    let holder_router = router.clone();
    let holder = tokio::spawn(async move { get_response(&holder_router, get("/slow")).await });
    tokio::time::sleep(HOLDER_HEAD_START).await;
    let queued_router = router.clone();
    let queued = tokio::spawn(async move { get_response(&queued_router, get("/")).await });
    tokio::time::sleep(HOLDER_HEAD_START).await;

    let overflow = get_response(&router, get("/")).await;
    assert_eq!(overflow.status(), StatusCode::SERVICE_UNAVAILABLE);

    assert_eq!(holder.await.unwrap().status(), StatusCode::OK);
    let queued = queued.await.unwrap();
    assert_eq!(queued.status(), StatusCode::OK);
    assert!(read_body_string(queued).await.contains("<p>rendered</p>"));

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn max_queued_from_config_applies_and_an_out_of_range_value_fails_boot() {
    let dir = make_ssr_dir(SSR_JS);
    let plugin = || {
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1)
            .with_limits(1, BUDGET)
            .unwrap()
    };
    let mut running = PluginHarness::new()
        .config_override("web_ssr.max_queued", 0)
        .plugin(plugin())
        .boot_http(Router::new(), None)
        .await
        .expect("boot WebSsrPlugin");
    let router = running.http().expect("http router");

    let holder_router = router.clone();
    let holder = tokio::spawn(async move { get_response(&holder_router, get("/slow")).await });
    tokio::time::sleep(HOLDER_HEAD_START).await;
    let rejected = get_response(&router, get("/")).await;
    assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(holder.await.unwrap().status(), StatusCode::OK);
    running.shutdown().await.expect("shutdown");

    let too_many = u64::try_from(tokio::sync::Semaphore::MAX_PERMITS).unwrap() + 1;
    let failed = PluginHarness::new()
        .config_override("web_ssr.max_queued", too_many)
        .plugin(plugin())
        .boot_http(Router::new(), None)
        .await;
    let err = failed
        .err()
        .expect("out-of-range max_queued must fail boot");
    assert!(err.to_string().contains("max_queued"), "{err}");
}

#[tokio::test]
async fn failed_navigations_get_the_client_rendered_shell_and_api_calls_keep_the_error() {
    let (_dir, mut running, router) = boot(0).await;

    for (path, status) in [
        ("/spin", StatusCode::GATEWAY_TIMEOUT),
        ("/throw", StatusCode::INTERNAL_SERVER_ERROR),
    ] {
        let shell = get_response(&router, navigate(path)).await;
        assert_eq!(shell.status(), status, "{path}");
        assert_eq!(shell.headers()[CACHE_CONTROL], "no-store", "{path}");
        let body = read_body_string(shell).await;
        assert!(body.contains("<title>Test SSR</title>"), "{path}: {body}");
        assert!(!body.contains("<p>rendered</p>"), "{path}: {body}");

        let api = get_response(&router, get(path)).await;
        assert_eq!(api.status(), status, "{path}");
        assert!(
            !read_body_string(api)
                .await
                .contains("<title>Test SSR</title>"),
            "{path}"
        );
    }

    let rendered = get_response(&router, navigate("/")).await;
    assert_eq!(rendered.status(), StatusCode::OK);
    assert!(read_body_string(rendered).await.contains("<p>rendered</p>"));

    running.shutdown().await.expect("shutdown");
}
