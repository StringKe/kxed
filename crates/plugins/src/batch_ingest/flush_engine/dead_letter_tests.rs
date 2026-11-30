use super::{FlushEngine, TrackedItem};
use crate::batch_ingest::metrics::PipelineCounters;
use crate::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchSink, DeadLetterKind,
    DeadLetterPolicy, DeadLetterReason,
};
use async_trait::async_trait;
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    id: u64,
    poisoned: bool,
}

struct ModeSink {
    fatal: bool,
    flushed: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchSink<Item> for ModeSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<Item>) -> Result<(), BatchFlushError> {
        if self.fatal {
            return Err(BatchFlushError::fatal("schema gone"));
        }
        if batch.iter().any(|item| item.poisoned) {
            return Err(BatchFlushError::poisoned("bad row"));
        }
        self.flushed
            .lock()
            .extend(batch.into_iter().map(|item| item.id));
        Ok(())
    }
}

type RecordedDeadLetters = Arc<Mutex<Vec<(u64, Option<String>, DeadLetterKind)>>>;

struct SelectiveDeadLetter {
    fail_ids: BTreeSet<u64>,
    recorded: RecordedDeadLetters,
}

#[async_trait]
impl BatchDeadLetterSink<Item> for SelectiveDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: Item,
        reason: DeadLetterReason,
    ) -> Result<(), String> {
        if self.fail_ids.contains(&item.id) {
            return Err(format!("dlq write failed for {}", item.id));
        }
        self.recorded
            .lock()
            .push((item.id, reason.record_id, reason.kind));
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

#[tokio::test]
async fn dead_letter_write_failure_excludes_only_failed_record_from_ackable_ids() {
    let flushed = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let mut fail_ids = BTreeSet::new();
    fail_ids.insert(2);
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(ModeSink {
            fatal: false,
            flushed: Arc::clone(&flushed),
        }),
        Some(Arc::new(SelectiveDeadLetter {
            fail_ids,
            recorded: Arc::clone(&recorded),
        })),
        Arc::new(PipelineCounters::new("orders")),
        BatchIngestConfig::default(),
        AppCtx::new(AppState::default()),
    );

    let batch = tracked_items(vec![
        Item {
            id: 1,
            poisoned: false,
        },
        Item {
            id: 2,
            poisoned: true,
        },
        Item {
            id: 3,
            poisoned: true,
        },
        Item {
            id: 4,
            poisoned: false,
        },
    ]);
    let outcome = engine.flush_tracked(batch, None).await;

    assert_eq!(*flushed.lock(), vec![1, 4]);
    assert_eq!(outcome.flushed_items, 2);
    assert_eq!(outcome.dead_letter_items, 1);
    assert_eq!(outcome.unacked_dead_letter_items, 1);
    assert_eq!(
        outcome.ackable_ids,
        vec!["1-0".to_owned(), "3-0".to_owned(), "4-0".to_owned()]
    );
    assert_eq!(
        *recorded.lock(),
        vec![(3, Some("3-0".to_owned()), DeadLetterKind::Poisoned)]
    );
}

#[tokio::test]
async fn partial_dead_letter_failure_on_fatal_batch_acks_only_persisted_records() {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let mut fail_ids = BTreeSet::new();
    fail_ids.insert(2);
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(ModeSink {
            fatal: true,
            flushed: Arc::new(Mutex::new(Vec::new())),
        }),
        Some(Arc::new(SelectiveDeadLetter {
            fail_ids,
            recorded: Arc::clone(&recorded),
        })),
        Arc::new(PipelineCounters::new("orders")),
        BatchIngestConfig::default(),
        AppCtx::new(AppState::default()),
    );

    let outcome = engine
        .flush_tracked(
            tracked_items(vec![
                Item {
                    id: 1,
                    poisoned: false,
                },
                Item {
                    id: 2,
                    poisoned: false,
                },
            ]),
            None,
        )
        .await;

    assert_eq!(outcome.dead_letter_items, 1);
    assert_eq!(outcome.unacked_dead_letter_items, 1);
    assert_eq!(outcome.ackable_ids, vec!["1-0".to_owned()]);
    assert_eq!(
        *recorded.lock(),
        vec![(1, Some("1-0".to_owned()), DeadLetterKind::Fatal)]
    );
}

#[tokio::test]
async fn require_sink_policy_withholds_ack_when_no_dead_letter_sink_configured() {
    let flushed = Arc::new(Mutex::new(Vec::new()));
    let cfg = BatchIngestConfig {
        dead_letter_policy: DeadLetterPolicy::RequireSink,
        ..BatchIngestConfig::default()
    };
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(ModeSink {
            fatal: false,
            flushed: Arc::clone(&flushed),
        }),
        None,
        Arc::new(PipelineCounters::new("orders")),
        cfg,
        AppCtx::new(AppState::default()),
    );

    let outcome = engine
        .flush_tracked(
            tracked_items(vec![
                Item {
                    id: 1,
                    poisoned: false,
                },
                Item {
                    id: 2,
                    poisoned: true,
                },
                Item {
                    id: 3,
                    poisoned: false,
                },
            ]),
            None,
        )
        .await;

    assert_eq!(*flushed.lock(), vec![1, 3]);
    assert_eq!(outcome.dead_letter_items, 0);
    assert_eq!(outcome.unacked_dead_letter_items, 1);
    assert_eq!(
        outcome.ackable_ids,
        vec!["1-0".to_owned(), "3-0".to_owned()]
    );
}

#[tokio::test]
async fn log_and_drop_policy_remains_backward_compatible_without_dead_letter_sink() {
    let cfg = BatchIngestConfig {
        dead_letter_policy: DeadLetterPolicy::LogAndDrop,
        ..BatchIngestConfig::default()
    };
    let engine = FlushEngine::new(
        "orders".to_owned(),
        Arc::new(ModeSink {
            fatal: true,
            flushed: Arc::new(Mutex::new(Vec::new())),
        }),
        None,
        Arc::new(PipelineCounters::new("orders")),
        cfg,
        AppCtx::new(AppState::default()),
    );

    let outcome = engine
        .flush_tracked(
            tracked_items(vec![Item {
                id: 1,
                poisoned: false,
            }]),
            None,
        )
        .await;

    assert_eq!(outcome.dead_letter_items, 1);
    assert_eq!(outcome.unacked_dead_letter_items, 0);
    assert_eq!(outcome.ackable_ids, vec!["1-0".to_owned()]);
}
