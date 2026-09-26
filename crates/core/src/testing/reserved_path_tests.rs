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

struct DuplicateOrders;

impl Plugin for DuplicateOrders {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
                graphs.merge_main(Router::new().route("/orders", get(|| async { "plugin" })))
            })
        })
    }
}

/// 路由冲突在 Transport 的 ready 阶段报出，错误本身必须说明是哪个 Plugin 的 transform、哪条路径。
#[tokio::test]
async fn http_harness_names_the_plugin_and_path_of_a_conflicting_transform() {
    let error = PluginHarness::new()
        .plugin(DuplicateOrders)
        .boot_http(
            Router::new().route("/orders", get(|| async { "host" })),
            None,
        )
        .await
        .err()
        .expect("a duplicate route must fail HTTP harness assembly")
        .to_string();
    assert!(error.contains("DuplicateOrders http_transform"), "{error}");
    assert!(error.contains("/orders"), "{error}");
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
