use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::config::{DEFAULT_MEMORY_LIMIT_BYTES, DEFAULT_STACK_LIMIT_BYTES};
use crate::web_ssr::context::{KxedSsrContext, KxedSsrRequest, KxedSsrServerOnly, KxedSsrViewer};
use crate::web_ssr::runtime::{QuickJsSsrPool, SsrRuntime};
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

const BENCH_BUDGET: Duration = Duration::from_secs(2);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bench_warm_pool_latency_throughput_and_memory() {
    let ssr_js = r#"
        export async function render(req) {
            const items = Array.from({ length: 12 }, (_, i) => `<li>Item ${i} (${req.context.locale})</li>`).join('');
            const data = JSON.parse(await __kxed_ssr_call('web_ssr_bridge.public_info', JSON.stringify({ route: req.url }), '{}'));
            return {
                status: 200,
                html: `<section data-theme="${req.cookies.theme ?? 'light'}"><h1>${data.echo.route}</h1><ul>${items}</ul></section>`,
            };
        }
    "#;
    let pool = Arc::new(
        QuickJsSsrPool::new(
            ssr_js.to_owned(),
            4,
            DEFAULT_MEMORY_LIMIT_BYTES,
            DEFAULT_STACK_LIMIT_BYTES,
        )
        .await
        .expect("warm pool"),
    );

    let origin = Url::parse("https://bench.test/").unwrap();
    let app_ctx = AppCtx::new(AppState::default());
    let handle = tokio::runtime::Handle::current();

    let mut latencies_us = Vec::with_capacity(200);
    for i in 0..200 {
        let mut cookies = BTreeMap::new();
        cookies.insert("theme".to_owned(), "dark".to_owned());
        let req = KxedSsrRequest {
            url: format!("https://bench.test/items/{i}"),
            method: "GET".to_owned(),
            headers: BTreeMap::new(),
            cookies,
            context: KxedSsrContext {
                locale: "zh-CN".to_owned(),
                fallback_locale: "en".to_owned(),
                tenant: None,
                viewer: KxedSsrViewer::default(),
                flags: BTreeMap::new(),
                trace_id: format!("bench-{i}"),
                build_id: "bench-build".to_owned(),
                api_version: 1,
                server_only: KxedSsrServerOnly::default(),
                plugins: BTreeMap::new(),
            },
        };
        let bridge = SsrRequestBridge::new(
            app_ctx.clone(),
            handle.clone(),
            origin.clone(),
            format!("bench-{i}"),
            1,
            32,
        );
        let t0 = Instant::now();
        let res = pool
            .render(req, bridge, BENCH_BUDGET)
            .await
            .expect("render");
        latencies_us.push(t0.elapsed().as_micros() as u64);
        assert_eq!(res.status, Some(200));
    }
    latencies_us.sort_unstable();
    let p50_us = latencies_us[latencies_us.len() / 2];
    let p95_us = latencies_us[(latencies_us.len() * 95) / 100];
    let p99_us = latencies_us[(latencies_us.len() * 99) / 100];

    let conc_start = Instant::now();
    let mut joins = Vec::new();
    for worker in 0..4 {
        let p = Arc::clone(&pool);
        let ctx = app_ctx.clone();
        let h = handle.clone();
        let o = origin.clone();
        joins.push(tokio::spawn(async move {
            for j in 0..50 {
                let req = KxedSsrRequest {
                    url: format!("https://bench.test/c/{worker}/{j}"),
                    method: "GET".to_owned(),
                    headers: BTreeMap::new(),
                    cookies: BTreeMap::new(),
                    context: KxedSsrContext {
                        locale: "en".to_owned(),
                        fallback_locale: "en".to_owned(),
                        tenant: None,
                        viewer: KxedSsrViewer::default(),
                        flags: BTreeMap::new(),
                        trace_id: format!("c-{worker}-{j}"),
                        build_id: "bench-build".to_owned(),
                        api_version: 1,
                        server_only: KxedSsrServerOnly::default(),
                        plugins: BTreeMap::new(),
                    },
                };
                let bridge =
                    SsrRequestBridge::new(ctx.clone(), h.clone(), o.clone(), "c".to_owned(), 1, 32);
                let out = p
                    .render(req, bridge, BENCH_BUDGET)
                    .await
                    .expect("concurrent render");
                assert_eq!(out.status, Some(200));
            }
        }));
    }
    for j in joins {
        j.await.unwrap();
    }
    let conc_ms = conc_start.elapsed().as_millis();
    let mem_bytes = pool.total_memory_bytes().await;
    eprintln!(
        "web_ssr bench: p50_us={p50_us} p95_us={p95_us} p99_us={p99_us} concurrent_200_ms={conc_ms} pool_malloc_bytes={mem_bytes}"
    );
    assert!(
        p50_us < 20_000,
        "p50_us={p50_us} exceeded 20ms median regression budget"
    );
    assert!(
        p95_us < 100_000,
        "p95_us={p95_us} exceeded 100ms tail regression budget"
    );
    assert!(
        mem_bytes < DEFAULT_MEMORY_LIMIT_BYTES * 4,
        "pool_malloc_bytes={mem_bytes} exceeded expected heap ceiling"
    );
}
