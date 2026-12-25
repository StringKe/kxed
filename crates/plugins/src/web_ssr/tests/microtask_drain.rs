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
