use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

static SPANS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

struct SpanNames {
    next: AtomicU64,
}

impl Subscriber for SpanNames {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, span: &Attributes<'_>) -> Id {
        SPANS.lock().unwrap().push(span.metadata().name());
        Id::from_u64(self.next.fetch_add(1, Ordering::Relaxed))
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[dispatch]
#[tracing::instrument]
async fn load_user(_ctx: &kxed::AppCtx, id: u64) -> std::result::Result<u64, AppErr> {
    Ok(id + 1)
}

#[dispatch]
#[tracing::instrument(skip(id), level = "info")]
async fn load_order(_ctx: &kxed::AppCtx, id: u64) -> std::result::Result<u64, AppErr> {
    Ok(id + 2)
}

#[dispatch]
#[tracing::instrument(name = "explicit_span")]
async fn load_named(_ctx: &kxed::AppCtx, id: u64) -> std::result::Result<u64, AppErr> {
    Ok(id + 3)
}

/// 函数体移到私有函数后，span 名仍是业务函数名，按函数名过滤 trace 才能命中。
#[tokio::test]
async fn instrumented_dispatch_spans_keep_the_business_function_name() {
    tracing::subscriber::set_global_default(SpanNames {
        next: AtomicU64::new(1),
    })
    .expect("first global subscriber");
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let ctx = running.app().clone();
    assert_eq!(load_user(&ctx, 1).await.expect("dispatch"), 2);
    assert_eq!(load_order(&ctx, 1).await.expect("dispatch"), 3);
    assert_eq!(load_named(&ctx, 1).await.expect("dispatch"), 4);
    running.shutdown().await.expect("shutdown");

    let spans = SPANS.lock().unwrap().clone();
    for name in ["load_user", "load_order", "explicit_span"] {
        assert!(spans.contains(&name), "{name} missing from {spans:?}");
    }
    assert!(
        !spans.iter().any(|name| name.starts_with("__kxed_local_")),
        "{spans:?}"
    );
}
