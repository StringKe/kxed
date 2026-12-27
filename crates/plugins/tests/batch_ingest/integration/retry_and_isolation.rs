//! 批写失败处理集成测试：Retryable 指数退避成功、Poisoned 二分精准隔离坏条、重试耗尽直入死信与 Fatal 直入死信。

use crate::support::{FlakySink, RecordingDeadLetter, TrackEvent};
use async_trait::async_trait;
use kxed_core::AppCtx;
use kxed_core::testing::PluginHarness;
use kxed_plugins::batch_ingest::{
    AppCtxBatchIngest, BatchFlushError, BatchIngestPlugin, BatchPipelineOptions, BatchPipelineSpec,
    BatchSink, DeadLetterKind, DeadLetterPolicy,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy)]
enum PoisonMode {
    Poisoned,
    AlwaysRetryable,
    Fatal,
}

#[derive(Clone)]
struct SelectiveFailSink {
    mode: PoisonMode,
    flushed: Arc<Mutex<Vec<u64>>>,
    calls: Arc<Mutex<Vec<usize>>>,
}

impl SelectiveFailSink {
    fn new(mode: PoisonMode) -> Self {
        Self {
            mode,
            flushed: Arc::new(Mutex::new(Vec::new())),
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn flushed_ids(&self) -> Vec<u64> {
        self.flushed.lock().clone()
    }

    fn call_sizes(&self) -> Vec<usize> {
        self.calls.lock().clone()
    }
}

#[async_trait]
impl BatchSink<TrackEvent> for SelectiveFailSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<TrackEvent>) -> Result<(), BatchFlushError> {
        self.calls.lock().push(batch.len());
        if batch.iter().any(|item| item.poisoned) {
            return Err(match self.mode {
                PoisonMode::Poisoned => BatchFlushError::poisoned("constraint violation"),
                PoisonMode::AlwaysRetryable => BatchFlushError::retryable("persistent bad row"),
                PoisonMode::Fatal => BatchFlushError::fatal("table dropped"),
            });
        }
        self.flushed
            .lock()
            .extend(batch.into_iter().map(|item| item.id));
        Ok(())
    }
}

#[tokio::test]
async fn retryable_failures_succeed_with_backoff_without_dead_letter() {
    let sink = FlakySink::new(2, Some(Duration::from_millis(5)));
    let dead_letter = RecordingDeadLetter::new();
    let spec = BatchPipelineSpec::new("events", sink.clone())
        .with_dead_letter(dead_letter.clone())
        .with_options(
            BatchPipelineOptions::new()
                .with_max_batch_items(3)
                .with_max_retries(3)
                .with_initial_backoff(Duration::from_millis(5))
                .with_max_backoff(Duration::from_millis(20)),
        );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    ingester
        .enqueue_many((1..=3).map(|id| TrackEvent::good(id, "ok")))
        .await
        .unwrap();
    ingester.flush().await.unwrap();

    assert_eq!(sink.attempts(), 3);
    assert_eq!(sink.flushed_ids(), vec![1, 2, 3]);
    assert!(dead_letter.records().is_empty());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn poisoned_batch_bisects_precisely_to_dead_letter_only_bad_items() {
    let sink = SelectiveFailSink::new(PoisonMode::Poisoned);
    let dead_letter = RecordingDeadLetter::new();
    let spec = BatchPipelineSpec::new("events", sink.clone())
        .with_dead_letter(dead_letter.clone())
        .with_options(
            BatchPipelineOptions::new()
                .with_max_batch_items(16)
                .with_isolate_poisoned(true),
        );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    let batch: Vec<TrackEvent> = (1..=16)
        .map(|id| {
            if id == 3 || id == 11 {
                TrackEvent::bad(id)
            } else {
                TrackEvent::good(id, "ok")
            }
        })
        .collect();
    ingester.enqueue_many(batch).await.unwrap();
    ingester.flush().await.unwrap();

    let expected_good: Vec<u64> = (1..=16).filter(|id| *id != 3 && *id != 11).collect();
    assert_eq!(sink.flushed_ids(), expected_good);
    let dlq = dead_letter.records();
    assert_eq!(dlq.len(), 2);
    assert_eq!(dlq[0].0.id, 3);
    assert_eq!(dlq[0].1.kind, DeadLetterKind::Poisoned);
    assert_eq!(dlq[1].0.id, 11);
    assert_eq!(dlq[1].1.kind, DeadLetterKind::Poisoned);

    let snapshot = ingester.snapshot();
    assert_eq!(snapshot.dead_letter_total, 2);
    assert_eq!(snapshot.flush_item_total, 14);
    assert_eq!(snapshot.buffered_items, 0);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn exhausted_retries_with_isolation_enabled_dead_letters_batch_without_bisecting() {
    let sink = SelectiveFailSink::new(PoisonMode::AlwaysRetryable);
    let dead_letter = RecordingDeadLetter::new();
    let spec = BatchPipelineSpec::new("events", sink.clone())
        .with_dead_letter(dead_letter.clone())
        .with_options(
            BatchPipelineOptions::new()
                .with_max_batch_items(8)
                .with_max_retries(1)
                .with_initial_backoff(Duration::from_millis(1))
                .with_max_backoff(Duration::from_millis(5))
                .with_isolate_poisoned(true),
        );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    let batch: Vec<TrackEvent> = (1..=8)
        .map(|id| {
            if id == 6 {
                TrackEvent::bad(id)
            } else {
                TrackEvent::good(id, "ok")
            }
        })
        .collect();
    ingester.enqueue_many(batch).await.unwrap();
    ingester.flush().await.unwrap();

    assert_eq!(sink.call_sizes(), vec![8, 8]);
    assert!(sink.flushed_ids().is_empty());
    let dlq = dead_letter.records();
    assert_eq!(dlq.len(), 8);
    assert!(dlq.iter().all(
        |(_, reason)| reason.kind == DeadLetterKind::RetriesExhausted && reason.attempts == 2
    ));

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn fatal_flush_error_routes_batch_directly_to_dead_letter() {
    let sink = SelectiveFailSink::new(PoisonMode::Fatal);
    let dead_letter = RecordingDeadLetter::new();
    let spec = BatchPipelineSpec::new("events", sink.clone())
        .with_dead_letter(dead_letter.clone())
        .with_options(
            BatchPipelineOptions::new()
                .with_max_batch_items(2)
                .with_max_retries(3),
        );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let ingester = ctx.batch_ingester::<TrackEvent>("events").unwrap();

    ingester
        .enqueue_many(vec![TrackEvent::good(1, "a"), TrackEvent::bad(2)])
        .await
        .unwrap();
    ingester.flush().await.unwrap();

    assert!(sink.flushed_ids().is_empty());
    let dlq = dead_letter.records();
    assert_eq!(dlq.len(), 2);
    assert!(
        dlq.iter()
            .all(|(_, reason)| reason.kind == DeadLetterKind::Fatal)
    );
    assert!(dlq.iter().all(|(_, reason)| reason.attempts == 1));

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn require_sink_dead_letter_policy_fails_boot_without_sink_and_passes_with_sink() {
    let missing_dlq_global = PluginHarness::new()
        .config_override("batch_ingest.dead_letter_policy", "require_sink")
        .plugin(
            BatchIngestPlugin::new()
                .with_pipeline("events", SelectiveFailSink::new(PoisonMode::Poisoned)),
        )
        .boot()
        .await
        .err()
        .unwrap();
    assert!(
        missing_dlq_global
            .to_string()
            .contains("BatchDeadLetterSink"),
        "{missing_dlq_global}"
    );

    let per_pipe_spec = BatchPipelineSpec::new("events", SelectiveFailSink::new(PoisonMode::Fatal))
        .with_options(
            BatchPipelineOptions::new().with_dead_letter_policy(DeadLetterPolicy::RequireSink),
        );
    let missing_dlq_pipe = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(per_pipe_spec))
        .boot()
        .await
        .err()
        .unwrap();
    assert!(
        missing_dlq_pipe.to_string().contains("BatchDeadLetterSink"),
        "{missing_dlq_pipe}"
    );

    let with_dlq_spec = BatchPipelineSpec::new("events", SelectiveFailSink::new(PoisonMode::Fatal))
        .with_dead_letter(RecordingDeadLetter::new())
        .with_options(
            BatchPipelineOptions::new().with_dead_letter_policy(DeadLetterPolicy::RequireSink),
        );
    let mut running = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(with_dlq_spec))
        .boot()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}
