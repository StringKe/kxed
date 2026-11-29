//! 有界背压策略集成测试：`Reject` 立即返 503 `batch_ingest_overloaded`，`Wait` 受请求剩余期限与取消信号约束并能在水位释放后恢复。

use crate::support::{GatedSink, TrackEvent};
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, AppErr, RequestContext, StatusCode};
use kxed_plugins::batch_ingest::{
    AppCtxBatchIngest, BackpressurePolicy, BatchIngestError, BatchIngestPlugin,
    BatchPipelineOptions, BatchPipelineSpec,
};
use std::time::{Duration, Instant};

const WAIT_DEADLINE_WINDOW: Duration = Duration::from_millis(60);
const LONG_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::test]
async fn reject_backpressure_returns_service_unavailable_when_item_or_byte_limit_is_full() {
    let sink = GatedSink::new();
    let spec = BatchPipelineSpec::new("events", sink.clone()).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(2)
            .with_max_buffered_items(2)
            .with_max_batch_bytes(1024)
            .with_max_buffered_bytes(1024)
            .with_backpressure(BackpressurePolicy::Reject),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    ingester
        .enqueue_many(vec![TrackEvent::good(1, "aa"), TrackEvent::good(2, "bb")])
        .await
        .unwrap();
    sink.wait_flush_entered().await;

    let error = ingester
        .enqueue(TrackEvent::good(3, "cc"))
        .await
        .unwrap_err();
    assert!(matches!(error, BatchIngestError::Overloaded { .. }));
    let http = AppErr::from(error);
    assert_eq!(http.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(http.code(), Some("batch_ingest_overloaded"));

    sink.release();
    ingester.flush().await.unwrap();
    assert_eq!(sink.flushed_count(), 2);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn wait_backpressure_unblocks_when_flush_frees_capacity() {
    let sink = GatedSink::new();
    let spec = BatchPipelineSpec::new("events", sink.clone()).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(2)
            .with_max_buffered_items(2)
            .with_max_batch_bytes(1024)
            .with_max_buffered_bytes(1024)
            .with_backpressure(BackpressurePolicy::Wait)
            .with_wait_timeout(LONG_WAIT_TIMEOUT),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    ingester
        .enqueue_many(vec![TrackEvent::good(1, "aa"), TrackEvent::good(2, "bb")])
        .await
        .unwrap();
    sink.wait_flush_entered().await;

    let waiter = {
        let ingester = ingester.clone();
        tokio::spawn(async move { ingester.enqueue(TrackEvent::good(3, "cc")).await })
    };
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(!waiter.is_finished());

    sink.release();
    tokio::time::timeout(EVENT_LIMIT, waiter)
        .await
        .expect("waiter should complete")
        .unwrap()
        .unwrap();
    ingester.flush().await.unwrap();
    assert_eq!(sink.flushed_count(), 3);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn wait_backpressure_honors_request_deadline_and_cancellation() {
    let sink = GatedSink::new();
    let spec = BatchPipelineSpec::new("events", sink.clone()).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(1)
            .with_max_buffered_items(1)
            .with_backpressure(BackpressurePolicy::Wait)
            .with_wait_timeout(LONG_WAIT_TIMEOUT),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();

    let base_ctx = AppCtx::new(running.app_state());
    base_ctx
        .batch_ingester::<TrackEvent>("events")
        .unwrap()
        .enqueue(TrackEvent::good(1, "hold"))
        .await
        .unwrap();
    sink.wait_flush_entered().await;

    let short_req = RequestContext::with_deadline(
        "req-deadline",
        running.app_state(),
        Instant::now() + WAIT_DEADLINE_WINDOW,
    );
    let short_ctx = AppCtx::with_request(short_req);
    let deadline_err = short_ctx
        .batch_ingester::<TrackEvent>("events")
        .unwrap()
        .enqueue(TrackEvent::good(2, "timeout"))
        .await
        .unwrap_err();
    assert!(matches!(
        deadline_err,
        BatchIngestError::DeadlineExceeded { .. }
    ));
    let http = AppErr::from(deadline_err);
    assert_eq!(http.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(http.code(), Some("batch_ingest_timeout"));

    let cancel_req = RequestContext::cancellable("req-cancel", running.app_state());
    let cancel_ctx = AppCtx::with_request(cancel_req.clone());
    let cancel_ingester = cancel_ctx.batch_ingester::<TrackEvent>("events").unwrap();
    let cancel_task =
        tokio::spawn(async move { cancel_ingester.enqueue(TrackEvent::good(3, "cancel")).await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    cancel_req.cancel();
    let cancel_err = tokio::time::timeout(EVENT_LIMIT, cancel_task)
        .await
        .expect("cancelled waiter should return")
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        cancel_err,
        BatchIngestError::DeadlineExceeded { .. }
    ));

    sink.release();
    running.shutdown().await.unwrap();
}
