use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;

use crate::batch_ingest::{
    BackpressurePolicy, BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchIngestError,
    BatchSink, DeadLetterPolicy, DeadLetterReason,
};

use super::MemoryPipeline;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    id: u64,
    fatal: bool,
}

struct CountingSink {
    sink_calls: Arc<Mutex<HashMap<u64, usize>>>,
    accepted: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchSink<Item> for CountingSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<Item>) -> Result<(), BatchFlushError> {
        let mut calls = self.sink_calls.lock().unwrap();
        for item in &batch {
            *calls.entry(item.id).or_default() += 1;
        }
        if batch.iter().any(|item| item.fatal) {
            return Err(BatchFlushError::fatal("always fatal"));
        }
        self.accepted
            .lock()
            .unwrap()
            .extend(batch.into_iter().map(|item| item.id));
        Ok(())
    }

    fn estimate_bytes(&self, _item: &Item) -> usize {
        64
    }
}

struct FlakyDeadLetter {
    fail_remaining: Arc<Mutex<HashMap<u64, usize>>>,
    dlq_calls: Arc<Mutex<HashMap<u64, usize>>>,
    delivered: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchDeadLetterSink<Item> for FlakyDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: Item,
        _reason: DeadLetterReason,
    ) -> Result<(), String> {
        *self.dlq_calls.lock().unwrap().entry(item.id).or_default() += 1;
        let mut rem = self.fail_remaining.lock().unwrap();
        if let Some(left) = rem.get_mut(&item.id)
            && *left > 0
        {
            *left -= 1;
            return Err(format!("dlq transient failure for {}", item.id));
        }
        self.delivered.lock().unwrap().push(item.id);
        Ok(())
    }
}

#[tokio::test]
async fn k050_require_sink_retains_and_retries_only_failed_dead_letter_without_reinvoking_sink() {
    for fail_times in [1_usize, 10_usize] {
        let sink_calls = Arc::new(Mutex::new(HashMap::new()));
        let dlq_calls = Arc::new(Mutex::new(HashMap::new()));
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let mut fail_map = HashMap::new();
        fail_map.insert(102_u64, fail_times);

        let config = BatchIngestConfig {
            max_batch_items: 10,
            flush_interval: Duration::from_millis(10),
            initial_backoff: Duration::from_millis(5),
            max_backoff: Duration::from_millis(15),
            drain_timeout: Duration::from_secs(3),
            dead_letter_policy: DeadLetterPolicy::RequireSink,
            ..Default::default()
        };

        let pipeline = MemoryPipeline::spawn(
            "k050_retry".to_owned(),
            config,
            Arc::new(CountingSink {
                sink_calls: Arc::clone(&sink_calls),
                accepted: Arc::new(Mutex::new(Vec::new())),
            }),
            Some(Arc::new(FlakyDeadLetter {
                fail_remaining: Arc::new(Mutex::new(fail_map)),
                dlq_calls: Arc::clone(&dlq_calls),
                delivered: Arc::clone(&delivered),
            })),
            AppCtx::new(AppState::default()),
        );

        let started = Instant::now();
        pipeline
            .enqueue_batch(
                vec![
                    Item {
                        id: 101,
                        fatal: true,
                    },
                    Item {
                        id: 102,
                        fatal: true,
                    },
                    Item {
                        id: 103,
                        fatal: true,
                    },
                ],
                None,
                None,
            )
            .await
            .unwrap();
        pipeline.flush().await.unwrap();
        let elapsed = started.elapsed();
        pipeline
            .drain_by(Instant::now() + EVENT_LIMIT)
            .await
            .unwrap();

        let calls = sink_calls.lock().unwrap();
        assert_eq!(calls.get(&101), Some(&1));
        assert_eq!(calls.get(&102), Some(&1));
        assert_eq!(calls.get(&103), Some(&1));

        let dlq = dlq_calls.lock().unwrap();
        assert_eq!(dlq.get(&101), Some(&1));
        assert_eq!(dlq.get(&102), Some(&(fail_times + 1)));
        assert_eq!(dlq.get(&103), Some(&1));

        let mut ids = delivered.lock().unwrap().clone();
        ids.sort_unstable();
        assert_eq!(ids, vec![101, 102, 103]);

        let snap = pipeline.snapshot();
        assert_eq!(snap.buffered_items, 0);
        assert_eq!(snap.dead_letter_total, 3);
        if fail_times == 10 {
            assert!(
                elapsed >= Duration::from_millis(30),
                "10 次退避应有真实延迟，实际仅 {elapsed:?}"
            );
        }
    }
}

#[tokio::test]
async fn k050_retained_dead_letters_count_toward_capacity_and_enforce_backpressure() {
    for policy in [BackpressurePolicy::Reject, BackpressurePolicy::Wait] {
        let mut fail_map = HashMap::new();
        fail_map.insert(102_u64, usize::MAX);
        let fail_remaining = Arc::new(Mutex::new(fail_map));
        let accepted = Arc::new(Mutex::new(Vec::new()));
        let delivered = Arc::new(Mutex::new(Vec::new()));

        let config = BatchIngestConfig {
            max_batch_items: 1,
            max_buffered_items: 1,
            max_batch_bytes: 128,
            max_buffered_bytes: 256,
            flush_interval: Duration::from_millis(5),
            initial_backoff: Duration::from_millis(10),
            max_backoff: Duration::from_millis(20),
            backpressure: policy,
            wait_timeout: Duration::from_millis(40),
            drain_timeout: Duration::from_secs(2),
            dead_letter_policy: DeadLetterPolicy::RequireSink,
            ..Default::default()
        };

        let pipeline = MemoryPipeline::spawn(
            "k050_capacity".to_owned(),
            config,
            Arc::new(CountingSink {
                sink_calls: Arc::new(Mutex::new(HashMap::new())),
                accepted: Arc::clone(&accepted),
            }),
            Some(Arc::new(FlakyDeadLetter {
                fail_remaining: Arc::clone(&fail_remaining),
                dlq_calls: Arc::new(Mutex::new(HashMap::new())),
                delivered: Arc::clone(&delivered),
            })),
            AppCtx::new(AppState::default()),
        );

        pipeline
            .enqueue_batch(
                vec![Item {
                    id: 102,
                    fatal: true,
                }],
                None,
                None,
            )
            .await
            .unwrap();
        // 等待 102 进入死信重试队列
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(pipeline.snapshot().buffered_items, 1);

        let err = pipeline
            .enqueue_batch(
                vec![Item {
                    id: 200,
                    fatal: false,
                }],
                None,
                None,
            )
            .await
            .unwrap_err();
        match policy {
            BackpressurePolicy::Reject => {
                assert!(matches!(
                    err,
                    BatchIngestError::Overloaded {
                        buffered_items: 1,
                        ..
                    }
                ));
            }
            BackpressurePolicy::Wait => {
                assert!(matches!(err, BatchIngestError::DeadlineExceeded { .. }));
            }
        }

        // 放行 102 的死信后，容量释放，200 可正常入队并交付
        fail_remaining.lock().unwrap().insert(102, 0);
        tokio::time::sleep(Duration::from_millis(40)).await;
        pipeline
            .enqueue_batch(
                vec![Item {
                    id: 200,
                    fatal: false,
                }],
                None,
                None,
            )
            .await
            .unwrap();
        pipeline.flush().await.unwrap();
        pipeline
            .drain_by(Instant::now() + EVENT_LIMIT)
            .await
            .unwrap();

        assert_eq!(*delivered.lock().unwrap(), vec![102]);
        assert_eq!(*accepted.lock().unwrap(), vec![200]);
    }
}

#[tokio::test]
async fn k050_flush_and_drain_report_undelivered_count_on_timeout() {
    let mut fail_map = HashMap::new();
    fail_map.insert(102_u64, usize::MAX);
    fail_map.insert(103_u64, usize::MAX);
    let delivered = Arc::new(Mutex::new(Vec::new()));

    let config = BatchIngestConfig {
        max_batch_items: 10,
        flush_interval: Duration::from_millis(5),
        initial_backoff: Duration::from_millis(15),
        max_backoff: Duration::from_millis(30),
        drain_timeout: Duration::from_millis(120),
        dead_letter_policy: DeadLetterPolicy::RequireSink,
        ..Default::default()
    };

    let pipeline = MemoryPipeline::spawn(
        "k050_timeout".to_owned(),
        config,
        Arc::new(CountingSink {
            sink_calls: Arc::new(Mutex::new(HashMap::new())),
            accepted: Arc::new(Mutex::new(Vec::new())),
        }),
        Some(Arc::new(FlakyDeadLetter {
            fail_remaining: Arc::new(Mutex::new(fail_map)),
            dlq_calls: Arc::new(Mutex::new(HashMap::new())),
            delivered: Arc::clone(&delivered),
        })),
        AppCtx::new(AppState::default()),
    );

    pipeline
        .enqueue_batch(
            vec![
                Item {
                    id: 101,
                    fatal: true,
                },
                Item {
                    id: 102,
                    fatal: true,
                },
                Item {
                    id: 103,
                    fatal: true,
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();

    let flush_err = pipeline.flush().await.unwrap_err();
    assert!(matches!(
        flush_err,
        BatchIngestError::UndeliveredDeadlineExceeded {
            undelivered_items: 2,
            ..
        }
    ));

    let drain_err = pipeline
        .drain_by(Instant::now() + Duration::from_millis(120))
        .await
        .unwrap_err();
    assert!(matches!(
        drain_err,
        BatchIngestError::UndeliveredDeadlineExceeded {
            undelivered_items: 2,
            ..
        }
    ));
    assert_eq!(*delivered.lock().unwrap(), vec![101]);
}

#[tokio::test]
async fn k050_log_and_drop_policy_preserves_existing_non_retaining_behavior() {
    let mut fail_map = HashMap::new();
    fail_map.insert(102_u64, 1_usize);
    let delivered = Arc::new(Mutex::new(Vec::new()));

    let config = BatchIngestConfig {
        max_batch_items: 10,
        flush_interval: Duration::from_millis(5),
        dead_letter_policy: DeadLetterPolicy::LogAndDrop,
        ..Default::default()
    };

    let pipeline = MemoryPipeline::spawn(
        "k050_log_and_drop".to_owned(),
        config,
        Arc::new(CountingSink {
            sink_calls: Arc::new(Mutex::new(HashMap::new())),
            accepted: Arc::new(Mutex::new(Vec::new())),
        }),
        Some(Arc::new(FlakyDeadLetter {
            fail_remaining: Arc::new(Mutex::new(fail_map)),
            dlq_calls: Arc::new(Mutex::new(HashMap::new())),
            delivered: Arc::clone(&delivered),
        })),
        AppCtx::new(AppState::default()),
    );

    pipeline
        .enqueue_batch(
            vec![
                Item {
                    id: 101,
                    fatal: true,
                },
                Item {
                    id: 102,
                    fatal: true,
                },
                Item {
                    id: 103,
                    fatal: true,
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();

    pipeline.flush().await.unwrap();
    pipeline
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    assert_eq!(*delivered.lock().unwrap(), vec![101, 103]);
    assert_eq!(pipeline.snapshot().buffered_items, 0);
}
