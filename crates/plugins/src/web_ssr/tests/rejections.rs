use super::*;
use crate::web_ssr::WebSsrPlugin;
use axum::body::Body;
use axum::http::StatusCode;
use parking_lot::Mutex;
use std::fmt::Debug;
use std::sync::Arc;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Default, Clone, Debug)]
struct Warned {
    message: String,
    name: String,
    error: String,
    request_id: String,
    stack: String,
}

impl Visit for Warned {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "request_id" => self.request_id = value.to_owned(),
            "stack" => self.stack = value.to_owned(),
            "name" => self.name = value.to_owned(),
            "error" => self.error = value.to_owned(),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        match field.name() {
            "message" => self.message = format!("{value:?}"),
            "error" => self.error = format!("{value:?}"),
            _ => {}
        }
    }
}

/// 只收 `kxed::web_ssr` 的 warn，按字段拆开，便于断言错误信息与 request_id。
struct WarnCapture(Arc<Mutex<Vec<Warned>>>);

impl Subscriber for WarnCapture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN && metadata.target() == "kxed::web_ssr"
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut warned = Warned::default();
        event.record(&mut warned);
        self.0.lock().push(warned);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[tokio::test]
async fn unhandled_rejections_are_logged_once_and_later_handled_ones_are_not() {
    let warned = Arc::new(Mutex::new(Vec::new()));
    let _guard = tracing::subscriber::set_default(WarnCapture(Arc::clone(&warned)));
    kxed_core::testing::pin_callsite_interest();

    let ssr_js = r#"
        export async function render() {
            Promise.reject(new Error('boom-unhandled'));
            const late = Promise.reject(new Error('handled-later'));
            await new Promise((resolve) => setTimeout(resolve, 1));
            late.catch(() => {});
            return { status: 200, html: 'rendered' };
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
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "logging must not change the render result"
    );
    let body = read_body_string(resp).await;
    assert!(body.contains("rendered"), "{body}");
    running.shutdown().await.expect("shutdown");

    let warned = warned.lock().clone();
    let rejections: Vec<_> = warned
        .iter()
        .filter(|w| w.message.contains("unhandled promise rejection"))
        .collect();
    assert_eq!(rejections.len(), 1, "{warned:?}");
    assert!(rejections[0].error.contains("boom-unhandled"), "{warned:?}");
    assert!(rejections[0].stack.contains("render"), "{warned:?}");
    assert!(!rejections[0].request_id.is_empty(), "{warned:?}");
}
