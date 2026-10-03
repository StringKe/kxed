//! HTTP 绑定到 loopback 之外时，缺 SecurityPlugin 或 management 端口各写一条启动期 warn。

use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

struct RuntimeWarnings(Arc<AtomicUsize>);

impl Subscriber for RuntimeWarnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN && metadata.target() == "kxed::runtime"
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 单线程 runtime：启动任务与 `ready` 都在本线程执行，线程级 subscriber 能看到全部事件。
async fn exposure_warnings(app: App) -> usize {
    let warnings = Arc::new(AtomicUsize::new(0));
    let _subscriber = tracing::subscriber::set_default(RuntimeWarnings(warnings.clone()));
    kxed_core::testing::pin_callsite_interest();
    let running = app
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("0.0.0.0:0".parse().unwrap())
        .routes(|router| {
            router.get("/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    running.shutdown().await.expect("shutdown");
    warnings.load(Ordering::SeqCst)
}

#[tokio::test]
async fn an_unprotected_public_bind_warns_for_security_and_operations() {
    assert_eq!(exposure_warnings(App::new()).await, 2);
}

#[tokio::test]
async fn security_and_a_management_port_keep_a_public_bind_quiet() {
    let app = App::new()
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .management_bind("127.0.0.1:0".parse().unwrap());
    assert_eq!(exposure_warnings(app).await, 0);
}
