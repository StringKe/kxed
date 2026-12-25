use crate::web_ssr::{
    KxedSsrContext, KxedSsrRequest, KxedSsrServerOnly, KxedSsrViewer, SsrRenderConfig, SsrRenderer,
    WebSsrError,
};
use std::collections::BTreeMap;
use std::time::Duration;

fn req_for(url: &str, trace_id: &str) -> KxedSsrRequest {
    KxedSsrRequest {
        url: url.to_owned(),
        method: "GET".to_owned(),
        headers: BTreeMap::new(),
        cookies: BTreeMap::new(),
        context: KxedSsrContext {
            locale: "en".to_owned(),
            fallback_locale: "en".to_owned(),
            tenant: None,
            viewer: KxedSsrViewer::default(),
            flags: BTreeMap::new(),
            trace_id: trace_id.to_owned(),
            build_id: "tdd".to_owned(),
            api_version: 1,
            server_only: KxedSsrServerOnly::default(),
            plugins: BTreeMap::new(),
        },
    }
}

/// 用例 1：微任务抛错后页面仍正常返回
#[tokio::test]
async fn microtask_throw_does_not_fail_page_render() {
    let script = r#"
        export async function render(req) {
            queueMicrotask(() => { throw new Error('background microtask boom'); });
            await new Promise((resolve) => setTimeout(resolve, 10));
            return { status: 200, html: '<main>ok-after-microtask-throw</main>' };
        }
    "#;
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(1))
        .await
        .expect("renderer");
    let tpl = renderer.compile(script).await.expect("compile");
    let out = tpl
        .render(req_for("https://site.test/a", "req-microtask"))
        .await
        .expect("page should still succeed when a microtask throws");
    assert_eq!(out.status, Some(200));
    assert_eq!(out.html, "<main>ok-after-microtask-throw</main>");
}

/// 用例 2：前一个请求留下多个会抛错的任务，同一个 Worker（pool_size(1)）紧接渲染下一个请求时，
/// 后者结果正确且前者的遗留任务不会在后者中执行
#[tokio::test]
async fn leaked_failing_jobs_from_previous_request_do_not_run_in_next_request() {
    let script = r#"
        export async function render(req) {
            if (req.url.endsWith('/first')) {
                // 留下一批会抛错的微任务与链式失败任务，在 render 返回后仍挂在 runtime 队列中
                for (let i = 0; i < 8; i++) {
                    queueMicrotask(() => {
                        queueMicrotask(() => {
                            throw new Error('leaked-job-' + i);
                        });
                        throw new Error('first-job-' + i);
                    });
                }
                return { status: 200, html: '<p>first-done</p>' };
            }
            // 第二个请求延时一个 tick，确保如果旧任务残留必定先在 drive 中触发
            await new Promise((resolve) => setTimeout(resolve, 10));
            return { status: 200, html: '<p>second-clean</p>' };
        }
    "#;
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(1))
        .await
        .expect("renderer");
    let tpl = renderer.compile(script).await.expect("compile");

    let first = tpl
        .render(req_for("https://site.test/first", "req-1"))
        .await
        .expect("first render should succeed");
    assert_eq!(first.html, "<p>first-done</p>");

    let second = tpl
        .render(req_for("https://site.test/second", "req-2"))
        .await
        .expect("second render on same worker must stay clean");
    assert_eq!(second.html, "<p>second-clean</p>");
}

/// 用例 3：不断产生抛错任务的脚本按预算返回超时，不得死循环卡住
#[tokio::test]
async fn infinite_throwing_microtask_loop_times_out_within_budget() {
    let script = r#"
        export async function render(req) {
            function spam() {
                queueMicrotask(spam);
                throw new Error('infinite-microtask-error');
            }
            queueMicrotask(spam);
            return await new Promise(() => {});
        }
    "#;
    let renderer = SsrRenderer::new(
        SsrRenderConfig::default()
            .with_pool_size(1)
            .with_budget(Duration::from_millis(120)),
    )
    .await
    .expect("renderer");
    let tpl = renderer.compile(script).await.expect("compile");

    let started = std::time::Instant::now();
    let err = tpl
        .render(req_for("https://site.test/spin", "req-spin"))
        .await
        .expect_err("infinite throwing microtasks must time out");
    assert!(
        matches!(err, WebSsrError::Timeout),
        "expected Timeout, got {err:?}"
    );
    const TIMEOUT_UPPER_BOUND: Duration = Duration::from_secs(3);
    assert!(
        started.elapsed() < TIMEOUT_UPPER_BOUND,
        "timeout took too long: {:?}",
        started.elapsed()
    );
}

/// 用例 4：`__kxed_ssr_call` 异步 bridge 在途时微任务抛错，页面仍正常返回 200
#[tokio::test]
async fn microtask_throw_while_ssr_call_in_flight_still_renders() {
    use super::{boot_web_ssr, get_response, make_ssr_dir, read_body_string};
    use crate::web_ssr::WebSsrPlugin;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};

    let ssr_js = r#"
        export async function render(req) {
            const p = __kxed_ssr_call(
                "web_ssr_bridge.public_info",
                JSON.stringify({ a: "in-flight" }),
                "{}"
            );
            queueMicrotask(() => { throw new Error('microtask-boom-during-ssr-call'); });
            const res = JSON.parse(await p);
            return {
                status: 200,
                html: `<main>${res.echo.a}</main>`,
            };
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

    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let html = read_body_string(resp).await;
    assert!(html.contains("<main>in-flight</main>"), "html={html}");

    running.shutdown().await.expect("shutdown");
}

/// 用例 5：Worker 标记 poisoned 丢弃后，下一次获取自动补建新 Worker，不会永久耗尽池子
#[tokio::test]
async fn poisoned_worker_is_replenished_on_next_acquire() {
    use crate::web_ssr::runtime::WorkerPool;
    use crate::web_ssr::runtime_worker::{create_configured_runtime, Worker};

    let mem = 32 * 1024 * 1024;
    let stack = 2 * 1024 * 1024;
    let rt = create_configured_runtime(mem, stack).await.expect("rt");
    let pool = WorkerPool::new(vec![Worker::new(rt, mem, stack)], mem, stack, None);

    // 第一次借出后标记作废并归还（drop 时不回池）
    {
        let mut lease = pool.acquire_worker().await.expect("first acquire");
        lease.worker.as_mut().expect("worker").poisoned = true;
    }

    // 第二次借出必须自动补建新 Worker，而非报 SSR worker pool exhausted
    let lease2 = pool
        .acquire_worker()
        .await
        .expect("pool should replenish poisoned worker");
    assert!(lease2.worker.is_some());
    drop(lease2);
    pool.shutdown().await;
}
