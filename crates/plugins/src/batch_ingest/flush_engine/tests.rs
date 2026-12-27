use super::{FlushEngine, TrackedItem};
use crate::batch_ingest::metrics::PipelineCounters;
use crate::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchItemOutcome, BatchOutcome,
    BatchSink, DeadLetterKind, DeadLetterReason,
};
use async_trait::async_trait;
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    id: u64,
    poisoned: bool,
}

#[derive(Clone, Copy)]
enum SinkMode {
    AlwaysRetryable,
    Poisoned,
    Fatal,
}

struct CountingSink {
    mode: SinkMode,
    call_batches: Arc<Mutex<Vec<Vec<u64>>>>,
    flushed: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchSink<Item> for CountingSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<Item>) -> Result<(), BatchFlushError> {
        let ids: Vec<u64> = batch.iter().map(|item| item.id).collect();
        self.call_batches.lock().push(ids);
        match self.mode {
            SinkMode::AlwaysRetryable => Err(BatchFlushError::retryable("downstream overloaded")),
            SinkMode::Fatal => Err(BatchFlushError::fatal("schema missing")),
            SinkMode::Poisoned => {
                if batch.iter().any(|item| item.poisoned) {
                    return Err(BatchFlushError::poisoned("bad row"));
                }
                self.flushed
                    .lock()
                    .extend(batch.into_iter().map(|item| item.id));
                Ok(())
            }
        }
    }
}

struct PartialRetrySink {
    call_batches: Arc<Mutex<Vec<Vec<u64>>>>,
}

#[async_trait]
impl BatchSink<Item> for PartialRetrySink {
    async fn flush(&self, _ctx: &AppCtx, _batch: Vec<Item>) -> Result<(), BatchFlushError> {
        unreachable!("flush_with_outcome is overridden")
    }

    async fn flush_with_outcome(
        &self,
        _ctx: &AppCtx,
        batch: Vec<Item>,
    ) -> Result<BatchOutcome, BatchFlushError> {
        let ids: Vec<u64> = batch.iter().map(|item| item.id).collect();
        self.call_batches.lock().push(ids);
        let outcomes = batch
            .into_iter()
            .map(|item| match item.id {
                1 => BatchItemOutcome::Accepted,
                2 => BatchItemOutcome::Rejected {
                    message: "bad payload".to_owned(),
                },
                _ => BatchItemOutcome::Retryable {
                    message: "temporary throttle".to_owned(),
                },
            })
            .collect();
        Ok(BatchOutcome::Partial(outcomes))
    }
}

type DeadLetterLog = Arc<Mutex<Vec<(u64, DeadLetterKind, u32)>>>;

struct RecordingDeadLetter {
    recorded: DeadLetterLog,
}

#[async_trait]
impl BatchDeadLetterSink<Item> for RecordingDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: Item,
        reason: DeadLetterReason,
    ) -> Result<(), String> {
        self.recorded
            .lock()
            .push((item.id, reason.kind, reason.attempts));
        Ok(())
    }
}

fn tracked_items(items: Vec<Item>) -> Vec<TrackedItem<Item>> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| TrackedItem {
            index,
            record_id: Some(format!("{}-0", item.id)),
            item,
        })
        .collect()
}

fn fast_config(max_retries: u32, isolate_poisoned: bool) -> BatchIngestConfig {
    BatchIngestConfig {
        max_retries,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(2),
        isolate_poisoned,
        ..BatchIngestConfig::default()
    }
}

#[tokio::test]
async fn retries_exhausted_does_not_bisect_even_when_isolate_poisoned_enabled() {
    let call_batches = Arc::new(Mutex::new(Vec::new()));
    let flushed = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(CountingSink {
            mode: SinkMode::AlwaysRetryable,
            call_batches: Arc::clone(&call_batches),
            flushed: Arc::clone(&flushed),
        }),
        Some(Arc::new(RecordingDeadLetter {
            recorded: Arc::clone(&recorded),
        })),
        Arc::new(PipelineCounters::new("orders")),
        fast_config(2, true),
        AppCtx::new(AppState::default()),
    );

    let batch = tracked_items(
        (1..=8)
            .map(|id| Item {
                id,
                poisoned: id == 6,
            })
            .collect(),
    );
    let outcome = engine.flush_tracked(batch, None).await;

    let calls = call_batches.lock().clone();
    assert_eq!(calls.len(), 3, "only initial attempt + max_retries calls");
    assert!(calls.iter().all(|ids| ids == &vec![1, 2, 3, 4, 5, 6, 7, 8]));
    assert!(flushed.lock().is_empty());
    assert_eq!(outcome.split_count, 0);
    assert_eq!(outcome.flushed_items, 0);
    assert_eq!(outcome.dead_letter_items, 8);
    assert_eq!(outcome.ackable_ids.len(), 8);

    let dlq = recorded.lock().clone();
    assert_eq!(dlq.len(), 8);
    assert!(
        dlq.iter()
            .all(|(_, kind, attempts)| *kind == DeadLetterKind::RetriesExhausted && *attempts == 3)
    );
}

#[tokio::test]
async fn poisoned_batch_still_bisects_and_isolates_only_bad_records() {
    let call_batches = Arc::new(Mutex::new(Vec::new()));
    let flushed = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(CountingSink {
            mode: SinkMode::Poisoned,
            call_batches: Arc::clone(&call_batches),
            flushed: Arc::clone(&flushed),
        }),
        Some(Arc::new(RecordingDeadLetter {
            recorded: Arc::clone(&recorded),
        })),
        Arc::new(PipelineCounters::new("orders")),
        fast_config(2, true),
        AppCtx::new(AppState::default()),
    );

    let batch = tracked_items(
        (1..=8)
            .map(|id| Item {
                id,
                poisoned: id == 2 || id == 6,
            })
            .collect(),
    );
    let outcome = engine.flush_tracked(batch, None).await;

    assert!(outcome.split_count > 0);
    assert_eq!(*flushed.lock(), vec![1, 3, 4, 5, 7, 8]);
    assert_eq!(outcome.flushed_items, 6);
    assert_eq!(outcome.dead_letter_items, 2);
    assert_eq!(
        *recorded.lock(),
        vec![
            (2, DeadLetterKind::Poisoned, 1),
            (6, DeadLetterKind::Poisoned, 1),
        ]
    );
}

#[tokio::test]
async fn fatal_batch_routes_directly_to_dead_letter_without_bisecting() {
    let call_batches = Arc::new(Mutex::new(Vec::new()));
    let flushed = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(CountingSink {
            mode: SinkMode::Fatal,
            call_batches: Arc::clone(&call_batches),
            flushed: Arc::clone(&flushed),
        }),
        Some(Arc::new(RecordingDeadLetter {
            recorded: Arc::clone(&recorded),
        })),
        Arc::new(PipelineCounters::new("orders")),
        fast_config(2, true),
        AppCtx::new(AppState::default()),
    );

    let batch = tracked_items(
        (1..=4)
            .map(|id| Item {
                id,
                poisoned: id == 2,
            })
            .collect(),
    );
    let outcome = engine.flush_tracked(batch, None).await;

    assert_eq!(call_batches.lock().len(), 1);
    assert!(flushed.lock().is_empty());
    assert_eq!(outcome.split_count, 0);
    assert_eq!(outcome.dead_letter_items, 4);
    assert_eq!(
        *recorded.lock(),
        vec![
            (1, DeadLetterKind::Fatal, 1),
            (2, DeadLetterKind::Fatal, 1),
            (3, DeadLetterKind::Fatal, 1),
            (4, DeadLetterKind::Fatal, 1),
        ]
    );
}

#[tokio::test]
async fn partial_retryable_exhaustion_dead_letters_remaining_without_bisecting() {
    let call_batches = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(PartialRetrySink {
            call_batches: Arc::clone(&call_batches),
        }),
        Some(Arc::new(RecordingDeadLetter {
            recorded: Arc::clone(&recorded),
        })),
        Arc::new(PipelineCounters::new("orders")),
        fast_config(1, true),
        AppCtx::new(AppState::default()),
    );

    let batch = tracked_items(
        (1..=4)
            .map(|id| Item {
                id,
                poisoned: false,
            })
            .collect(),
    );
    let outcome = engine.flush_tracked(batch, None).await;

    assert_eq!(*call_batches.lock(), vec![vec![1, 2, 3, 4], vec![3, 4]]);
    assert_eq!(outcome.split_count, 0);
    assert_eq!(outcome.flushed_items, 1);
    assert_eq!(outcome.dead_letter_items, 3);
    assert_eq!(
        *recorded.lock(),
        vec![
            (2, DeadLetterKind::Poisoned, 1),
            (3, DeadLetterKind::RetriesExhausted, 2),
            (4, DeadLetterKind::RetriesExhausted, 2),
        ]
    );
}
