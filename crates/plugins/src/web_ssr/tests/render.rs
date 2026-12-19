use crate::web_ssr::{
    KxedSsrContext, KxedSsrRequest, KxedSsrResult, KxedSsrServerOnly, KxedSsrViewer,
    SsrRenderConfig, SsrRenderer, WebSsrError,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;

fn request(url: &str, locale: &str, plugins: serde_json::Value) -> KxedSsrRequest {
    let mut ctx_plugins = BTreeMap::new();
    ctx_plugins.insert("website".to_owned(), plugins);
    KxedSsrRequest {
        url: url.to_owned(),
        method: "GET".to_owned(),
        headers: BTreeMap::new(),
        cookies: BTreeMap::new(),
        context: KxedSsrContext {
            locale: locale.to_owned(),
            fallback_locale: "en".to_owned(),
            tenant: None,
            viewer: KxedSsrViewer::default(),
            flags: BTreeMap::new(),
            trace_id: format!("t-{locale}"),
            build_id: "test-build".to_owned(),
            api_version: 1,
            server_only: KxedSsrServerOnly::default(),
            plugins: ctx_plugins,
        },
    }
}

const PAGE_BUNDLE: &str = r#"
    export async function render(req) {
        const site = req.context.plugins.website;
        return {
            status: 200,
            html: `<!doctype html><html lang="${req.context.locale}"><body><h1>${site.title}</h1><p>${site.page}</p><!--ws:state--></body></html>`,
            htmlAttrs: { lang: req.context.locale },
        };
    }
"#;

#[tokio::test]
async fn one_bundle_renders_multiple_pages_and_locales() {
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(2))
        .await
        .expect("renderer");
    let template = renderer.compile(PAGE_BUNDLE).await.expect("compile");

    let en = template
        .render(request(
            "https://site.test/en/",
            "en",
            json!({"title": "Hello", "page": "home"}),
        ))
        .await
        .expect("render en");
    let hi = template
        .render(request(
            "https://site.test/hi/landing/",
            "hi",
            json!({"title": "नमस्ते", "page": "landing"}),
        ))
        .await
        .expect("render hi");
    let en_again = template
        .render(request(
            "https://site.test/en/",
            "en",
            json!({"title": "Hello", "page": "home"}),
        ))
        .await
        .expect("render en again");

    assert!(en.html.contains("<html lang=\"en\">"));
    assert!(en.html.contains("<h1>Hello</h1>"));
    assert_eq!(en.html, en_again.html);
    assert!(hi.html.contains("<html lang=\"hi\">"));
    assert!(hi.html.contains("<h1>नमस्ते</h1>"));
    assert!(hi.html.contains("<p>landing</p>"));
    assert_ne!(en.html, hi.html);
    assert_eq!(
        en.html_attrs
            .as_ref()
            .and_then(|a| a.get("lang"))
            .map(String::as_str),
        Some("en")
    );
    renderer.shutdown().await;
}

#[tokio::test]
async fn render_failure_reports_js_error_and_timeout_interrupts() {
    let renderer = SsrRenderer::new(
        SsrRenderConfig::default()
            .with_pool_size(1)
            .with_budget(Duration::from_millis(200)),
    )
    .await
    .expect("renderer");

    let failing = renderer
        .compile(r#"export function render() { throw new Error("boom-here"); }"#)
        .await
        .expect("compile failing");
    let err = failing
        .render(request("https://site.test/", "en", json!({})))
        .await
        .expect_err("throws");
    match err {
        WebSsrError::Runtime(msg) => assert!(msg.contains("boom-here"), "{msg}"),
        other => panic!("unexpected error: {other}"),
    }

    let spinning = renderer
        .compile(r#"export function render() { while (true) {} }"#)
        .await
        .expect("compile spinning");
    let err = spinning
        .render(request("https://site.test/", "en", json!({})))
        .await
        .expect_err("times out");
    assert!(matches!(err, WebSsrError::Timeout), "{err}");
    renderer.shutdown().await;
}

#[tokio::test]
async fn render_state_is_isolated_between_calls() {
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(1))
        .await
        .expect("renderer");
    let template = renderer
        .compile(
            r#"
            export async function render(req) {
                globalThis.counter = (globalThis.counter ?? 0) + 1;
                return { html: `<i>${globalThis.counter}</i>${req.context.plugins.website.n}` };
            }
            "#,
        )
        .await
        .expect("compile");
    let a = template
        .render(request("https://site.test/", "en", json!({"n": 1})))
        .await
        .expect("first");
    let b = template
        .render(request("https://site.test/", "en", json!({"n": 2})))
        .await
        .expect("second");
    assert_eq!(a.html, "<i>1</i>1");
    assert_eq!(b.html, "<i>1</i>2");
    renderer.shutdown().await;
}

#[tokio::test]
async fn render_respects_queue_limit_and_memory_limit() {
    let renderer = SsrRenderer::new(
        SsrRenderConfig::default()
            .with_pool_size(1)
            .with_concurrency(1)
            .with_max_queued(0)
            .with_budget(Duration::from_millis(400)),
    )
    .await
    .expect("renderer");
    let slow = renderer
        .compile(
            r#"
            export async function render(req) {
                await new Promise((resolve) => setTimeout(resolve, 150));
                return { html: "done" };
            }
            "#,
        )
        .await
        .expect("compile slow");
    let slow_for_first = slow.clone();
    let first = tokio::spawn(async move {
        slow_for_first
            .render(request("https://site.test/", "en", json!({})))
            .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let second = slow
        .render(request("https://site.test/", "en", json!({})))
        .await;
    assert!(matches!(second, Err(WebSsrError::Busy)), "{second:?}");
    let first = first.await.expect("join");
    assert_eq!(first.expect("first render").html, "done");
    renderer.shutdown().await;

    let bounded = SsrRenderer::new(
        SsrRenderConfig::default()
            .with_pool_size(1)
            .with_max_memory_bytes(4 * 1024 * 1024)
            .with_max_stack_bytes(2 * 1024 * 1024),
    )
    .await
    .expect("bounded renderer");
    let hog = bounded
        .compile(
            r#"
            export function render() {
                const chunks = [];
                for (let i = 0; i < 64; i++) chunks.push("x".repeat(1024 * 1024));
                return { html: String(chunks.length) };
            }
            "#,
        )
        .await
        .expect("compile hog");
    let err = hog
        .render(request("https://site.test/", "en", json!({})))
        .await
        .expect_err("memory limit");
    assert!(matches!(err, WebSsrError::Runtime(_)), "{err}");
    bounded.shutdown().await;
}

#[tokio::test]
async fn render_rejects_blacklisted_imports_at_compile() {
    let renderer = SsrRenderer::new(SsrRenderConfig::default())
        .await
        .expect("renderer");
    let err = renderer
        .compile(r#"import fs from "node:fs"; export function render() { return fs; }"#)
        .await
        .err()
        .expect("rejected");
    assert!(matches!(err, WebSsrError::SandboxViolation(_)), "{err}");
    assert!(renderer.compile("   ").await.is_err());
    let result: Result<KxedSsrResult, _> = renderer
        .render_source(
            r#"export async function render(req) { return { html: req.url }; }"#,
            request("https://site.test/a", "en", json!({})),
        )
        .await;
    assert_eq!(result.expect("render_source").html, "https://site.test/a");
}
