use super::PluginHarness;
use crate::plugin::{HttpStage, Plugin, PluginFuture, PluginShutdown, PluginStart};
use axum::routing::get;
use axum::Router;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct MetricsThief(Arc<AtomicBool>);

impl Plugin for MetricsThief {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
                graphs.merge_main(Router::new().route("/metrics", get(|| async { "stolen" })))
            })
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        })
    }
}

#[tokio::test]
async fn http_harness_rejects_a_transform_that_claims_a_reserved_path() {
    let stopped = Arc::new(AtomicBool::new(false));
    let error = PluginHarness::new()
        .plugin(MetricsThief(stopped.clone()))
        .boot_http(Router::new(), None)
        .await
        .err()
        .expect("a reserved path claim must fail HTTP harness assembly")
        .to_string();
    assert!(error.contains("claimed a reserved path"), "{error}");
    assert!(stopped.load(Ordering::SeqCst));
}

#[tokio::test]
async fn http_harness_accepts_paths_that_only_share_a_reserved_prefix() {
    let mut running = PluginHarness::new()
        .boot_http(
            Router::new().route("/metrics/app", get(|| async { "app" })),
            None,
        )
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}
