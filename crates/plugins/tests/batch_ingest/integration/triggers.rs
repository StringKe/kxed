//! 三触发刷批引擎集成测试：按条数、按估算字节、按滞留时间窗口先到即刷，以及超大单次提交拦截。

use crate::support::{RecordingSink, TrackEvent};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugins::batch_ingest::{
    AppCtxBatchIngest, BatchIngestError, BatchIngestPlugin, BatchPipelineOptions, BatchPipelineSpec,
};
use std::time::Duration;

const LONG_INTERVAL: Duration = Duration::from_secs(60);
const SHORT_INTERVAL: Duration = Duration::from_millis(60);

#[tokio::test]
async fn item_count_threshold_flushes_immediately_before_interval_elapses() {
    let sink = RecordingSink::new();
    let spec = BatchPipelineSpec::new("events", sink.clone()).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(4)
            .with_max_batch_bytes(64 * 1024)
            .with_flush_interval(LONG_INTERVAL),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    for id in 1..=4 {
        ingester.enqueue(TrackEvent::good(id, "a")).await.unwrap();
    }
    sink.wait_for_items(4).await;
    assert_eq!(sink.batches().len(), 1);
    assert_eq!(sink.batches()[0].len(), 4);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn estimated_byte_threshold_flushes_before_item_limit_or_interval() {
    let sink = RecordingSink::new();
    let spec = BatchPipelineSpec::new("events", sink.clone()).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(100)
            .with_max_batch_bytes(128)
            .with_max_buffered_bytes(1024)
            .with_flush_interval(LONG_INTERVAL),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    // 恰好达到 128 字节时立即单批刷出 2 条，不等 60s 窗口。
    ingester
        .enqueue(TrackEvent::good(1, "x".repeat(64)))
        .await
        .unwrap();
    ingester
        .enqueue(TrackEvent::good(2, "y".repeat(64)))
        .await
        .unwrap();
    sink.wait_for_items(2).await;
    assert_eq!(sink.batches().len(), 1);

    // 两条各 70 字节合计超过 128 字节时，先立刻切批刷出第 1 条（严格不超 128 字节），第 2 条由后续触发或停机排空。
    ingester
        .enqueue(TrackEvent::good(3, "a".repeat(70)))
        .await
        .unwrap();
    ingester
        .enqueue(TrackEvent::good(4, "b".repeat(70)))
        .await
        .unwrap();
    sink.wait_for_items(3).await;
    assert_eq!(sink.batches().len(), 2);
    assert_eq!(sink.batches()[1].len(), 1);

    running.shutdown().await.unwrap();
    let ids: Vec<u64> = sink.all_items().into_iter().map(|item| item.id).collect();
    assert_eq!(ids, vec![1, 2, 3, 4]);
}

#[tokio::test]
async fn flush_interval_triggers_partial_batch_without_manual_flush() {
    let sink = RecordingSink::new();
    let spec = BatchPipelineSpec::new("events", sink.clone()).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(500)
            .with_max_batch_bytes(64 * 1024)
            .with_flush_interval(SHORT_INTERVAL),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    ingester
        .enqueue_many(vec![TrackEvent::good(10, "a"), TrackEvent::good(11, "b")])
        .await
        .unwrap();

    sink.wait_for_items(2).await;
    assert_eq!(sink.batches().len(), 1);
    assert_eq!(sink.all_items().len(), 2);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn oversized_single_submission_returns_payload_too_large() {
    let sink = RecordingSink::new();
    let spec = BatchPipelineSpec::new("events", sink).with_options(
        BatchPipelineOptions::new()
            .with_max_batch_items(10)
            .with_max_batch_bytes(128)
            .with_max_buffered_items(10)
            .with_max_buffered_bytes(256),
    );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    let error = ingester
        .enqueue(TrackEvent::good(1, "z".repeat(300)))
        .await
        .unwrap_err();
    assert!(matches!(error, BatchIngestError::PayloadTooLarge { .. }));
    let http = AppErr::from(error);
    assert_eq!(http.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(http.code(), Some("batch_ingest_too_large"));

    running.shutdown().await.unwrap();
}
