use super::*;
use crate::web_ssr::{
    smoke_check_ssr_bundle, KxedSsrContext, KxedSsrRequest, KxedSsrServerOnly, KxedSsrViewer,
    SmokeOptions, SsrRenderConfig, SsrRenderer, WebSsrError, WebSsrPlugin,
};
use axum::body::Body;
use axum::http::StatusCode;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

pub(super) fn request() -> KxedSsrRequest {
    KxedSsrRequest {
        url: "https://site.test/".to_owned(),
        method: "GET".to_owned(),
        headers: BTreeMap::new(),
        cookies: BTreeMap::new(),
        context: KxedSsrContext {
            locale: "en".to_owned(),
            fallback_locale: "en".to_owned(),
            tenant: None,
            viewer: KxedSsrViewer::default(),
            flags: BTreeMap::new(),
            trace_id: "t-diag".to_owned(),
            build_id: "test-build".to_owned(),
            api_version: 1,
            server_only: KxedSsrServerOnly::default(),
            plugins: BTreeMap::new(),
        },
    }
}

async fn render_error(source: &str) -> WebSsrError {
    let renderer = SsrRenderer::new(
        SsrRenderConfig::default()
            .with_pool_size(1)
            .with_budget(Duration::from_secs(2)),
    )
    .await
    .expect("renderer");
    let template = renderer.compile(source).await.expect("compile");
    let err = template.render(request()).await.expect_err("render fails");
    renderer.shutdown().await;
    err
}

#[tokio::test]
async fn render_errors_keep_name_message_stack_and_browser_global_hint() {
    let error = render_error(r#"export function render() { throw new Error("boom-here"); }"#)
        .await
        .to_string();
    assert!(error.contains("Error: boom-here"), "{error}");
    assert!(error.contains("at render (ssr.js:"), "{error}");

    let object = render_error(r#"export function render() { throw {}; }"#)
        .await
        .to_string();
    assert!(object.contains("Uncaught object: {}"), "{object}");
    assert!(
        object.contains("at rejectWith (__kxed_runner.js:"),
        "{object}"
    );

    let text = render_error(r#"export function render() { throw "str"; }"#)
        .await
        .to_string();
    assert!(text.contains("Uncaught string: str"), "{text}");
    assert!(text.contains("at rejectWith (__kxed_runner.js:"), "{text}");

    let cross_realm = render_error(
        r#"export function render() {
            throw { name: "RangeError", message: "cross realm", stack: "RangeError: cross realm\n    at render (ssr.js:9:9)" };
        }"#,
    )
    .await
    .to_string();
    assert!(
        cross_realm.contains("RangeError: cross realm"),
        "{cross_realm}"
    );
    assert!(
        cross_realm.contains("at render (ssr.js:9:9)"),
        "{cross_realm}"
    );

    let caused = render_error(
        r#"export function render() {
            throw new Error("outer", { cause: new TypeError("inner") });
        }"#,
    )
    .await
    .to_string();
    assert!(caused.contains("Error: outer"), "{caused}");
    assert!(caused.contains("Caused by: TypeError: inner"), "{caused}");

    let location =
        render_error(r#"export function render() { return { html: location.pathname }; }"#)
            .await
            .to_string();
    assert!(
        location.contains("ReferenceError: location is not defined"),
        "{location}"
    );
    assert!(
        location.contains(
            "kxed web_ssr: browser global 'location' is not available during SSR; read it in an effect callback / onSettled or guard with isServer"
        ),
        "{location}"
    );
    assert!(location.contains("at render (ssr.js:"), "{location}");

    for global in ["navigator", "history", "self", "structuredClone"] {
        let err = render_error(&format!(
            "export function render() {{ return {{ html: {global}.toString() }}; }}"
        ))
        .await
        .to_string();
        assert!(
            err.contains(&format!(
                "browser global '{global}' is not available during SSR"
            )),
            "{global}: {err}"
        );
    }
}

#[tokio::test]
async fn typeof_browser_globals_stays_undefined_in_renderer_and_smoke_check() {
    let source = r#"
        export async function render() {
            return {
                status: 200,
                html: JSON.stringify({
                    window: typeof window,
                    document: typeof document,
                    location: typeof location,
                    navigator: typeof navigator,
                    history: typeof history,
                    self: typeof self,
                    structuredClone: typeof structuredClone,
                }),
            };
        }
    "#;
    let expected = r#"{"window":"undefined","document":"undefined","location":"undefined","navigator":"undefined","history":"undefined","self":"undefined","structuredClone":"undefined"}"#;
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(1))
        .await
        .expect("renderer");
    let template = renderer.compile(source).await.expect("compile");
    let result = template.render(request()).await.expect("render");
    assert_eq!(result.html, expected);
    renderer.shutdown().await;

    let report = smoke_check_ssr_bundle(source, SmokeOptions::default())
        .await
        .expect("smoke");
    assert_eq!(report.html_bytes, expected.len());
}

#[tokio::test]
async fn smoke_check_reports_script_error_details_like_the_production_sandbox() {
    let location_source = r#"export function render() { return { html: location.pathname }; }"#;
    let smoke = smoke_check_ssr_bundle(location_source, SmokeOptions::default())
        .await
        .expect_err("smoke fails")
        .to_string();
    let production = render_error(location_source).await.to_string();
    assert!(
        smoke.contains("ReferenceError: location is not defined"),
        "{smoke}"
    );
    assert!(
        smoke.contains("browser global 'location' is not available during SSR"),
        "{smoke}"
    );
    assert!(smoke.contains("at render (ssr.js:"), "{smoke}");
    assert!(
        production.contains("ReferenceError: location is not defined"),
        "{production}"
    );
    assert!(production.contains("at render (ssr.js:"), "{production}");

    let intl = r#"export function render() { return { html: Object.getOwnPropertyNames(Intl).join(",") }; }"#;
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(1))
        .await
        .expect("renderer");
    let template = renderer.compile(intl).await.expect("compile");
    let result = template.render(request()).await.expect("render");
    assert_eq!(
        result.html,
        "DateTimeFormat,getCanonicalLocales,NumberFormat,PluralRules"
    );
    renderer.shutdown().await;
}

#[derive(Default, Clone, Debug)]
struct Logged {
    message: String,
    fields: BTreeMap<String, String>,
}

impl Visit for Logged {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields
            .insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        let rendered = format!("{value:?}");
        if field.name() == "message" {
            self.message = rendered;
        } else {
            self.fields.insert(field.name().to_owned(), rendered);
        }
    }
}

struct ErrorCapture(Arc<Mutex<Vec<Logged>>>);

impl Subscriber for ErrorCapture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::ERROR && metadata.target() == "kxed::web_ssr"
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut logged = Logged::default();
        event.record(&mut logged);
        self.0.lock().push(logged);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[tokio::test]
async fn plugin_http_failure_logs_structured_error_and_formats_console_errors() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let _guard = tracing::subscriber::set_default(ErrorCapture(Arc::clone(&captured)));
    kxed_core::testing::pin_callsite_interest();

    let ssr_js = r#"
        export async function render() {
            console.error("直出渲染出错", new Error("boom-http"));
            return { html: location.pathname };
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

    let resp = get_response(
        &router,
        Request::get("/")
            .header("accept", "application/json")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    running.shutdown().await.expect("shutdown");

    let events = captured.lock().clone();
    let script = events
        .iter()
        .find(|event| event.message == "SSR render script threw")
        .unwrap_or_else(|| panic!("missing script failure log: {events:?}"));
    assert_eq!(
        script.fields.get("name").map(String::as_str),
        Some("ReferenceError")
    );
    assert!(
        script
            .fields
            .get("message")
            .is_some_and(|message| message.contains("location is not defined")
                && message.contains("browser global 'location' is not available during SSR")),
        "{script:?}"
    );
    assert!(
        script
            .fields
            .get("stack")
            .is_some_and(|stack| stack.contains("at render (ssr.js:")),
        "{script:?}"
    );
    assert!(
        script
            .fields
            .get("error")
            .is_some_and(|error| error.contains("ReferenceError: location is not defined")),
        "{script:?}"
    );

    let console = events
        .iter()
        .find(|event| event.message.starts_with("直出渲染出错"))
        .unwrap_or_else(|| panic!("missing console.error log: {events:?}"));
    assert!(!console.message.contains("{}"), "{console:?}");
    assert!(console.message.contains("Error: boom-http"), "{console:?}");
    assert!(
        console.message.contains("at render (ssr.js:"),
        "{console:?}"
    );
}
