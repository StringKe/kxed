//! `Logging::layer` 在 stdout 输出之外追加的 Layer 收到同一批事件，丢行计数仍进 `/metrics`。
//! 全局 subscriber 每个进程只能装一次，nextest 让每个用例独占进程。

use crate::transport_limits::{http_get, split_response};
use kxed::logging::tracing_subscriber::layer::{Context, Layer};
use kxed::logging::Logging;
use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Clone, Default)]
struct ServerErrorWarnings(Arc<AtomicUsize>);

impl<S: kxed::tracing::Subscriber> Layer<S> for ServerErrorWarnings {
    fn on_event(&self, event: &kxed::tracing::Event<'_>, _: Context<'_, S>) {
        let metadata = event.metadata();
        if *metadata.level() == kxed::tracing::Level::WARN && metadata.target().starts_with("kxed")
        {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_added_layer_sees_server_error_warnings_beside_the_stdout_writer() {
    let warnings = ServerErrorWarnings::default();
    let _guard = Logging::new()
        .filter("warn")
        .layer(warnings.clone())
        .init()
        .expect("install logging with an extra layer");
    let running = App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            router.get("/broken", || async {
                Err::<&str, _>(AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "broken"))
            });
        })
        .start()
        .await
        .expect("start");
    let before = warnings.0.load(Ordering::SeqCst);
    let (status, _) = split_response(&http_get(running.http, "/broken", "").await);
    assert_eq!(status, 500);
    let metrics = http_get(running.http, "/metrics", "").await;
    running.shutdown().await.expect("shutdown");

    assert!(
        warnings.0.load(Ordering::SeqCst) > before,
        "the extra layer saw the 5xx warning"
    );
    assert!(
        metrics.contains("\nkxed_log_dropped_lines_total "),
        "{metrics}"
    );
}
