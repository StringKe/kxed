use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;
use serde::{Deserialize, Serialize};

use crate::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchIngestError, BatchItemOutcome,
    BatchOutcome, BatchPipelineSpec, BatchSink, DeadLetterPolicy, DeadLetterReason,
};

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    id: u64,
    fatal: bool,
}

struct CountingSink {
    sink_calls: Arc<Mutex<HashMap<u64, usize>>>,
    accepted: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchSink<Record> for CountingSink {
    async fn flush(&self, _ctx: &AppCtx, _batch: Vec<Record>) -> Result<(), BatchFlushError> {
        Ok(())
    }

    async fn flush_with_outcome(
        &self,
        _ctx: &AppCtx,
        batch: Vec<Record>,
    ) -> Result<BatchOutcome, BatchFlushError> {
        if batch.iter().all(|r| r.fatal) {
            let mut calls = self.sink_calls.lock().unwrap();
            for r in &batch {
                *calls.entry(r.id).or_default() += 1;
            }
            return Err(BatchFlushError::fatal("main sink fatal"));
        }
        let mut outcomes = Vec::with_capacity(batch.len());
        let mut calls = self.sink_calls.lock().unwrap();
        let mut accepted = self.accepted.lock().unwrap();
        for r in batch {
            *calls.entry(r.id).or_default() += 1;
            if r.fatal {
                outcomes.push(BatchItemOutcome::Rejected {
                    message: "rejected".to_owned(),
                });
            } else {
                accepted.push(r.id);
                outcomes.push(BatchItemOutcome::Accepted);
            }
        }
        Ok(BatchOutcome::Partial(outcomes))
    }
}

struct FlakyDeadLetter {
    fail_remaining: Arc<Mutex<HashMap<u64, usize>>>,
    dlq_calls: Arc<Mutex<HashMap<u64, usize>>>,
    delivered: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchDeadLetterSink<Record> for FlakyDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: Record,
        _reason: DeadLetterReason,
    ) -> Result<(), String> {
        *self.dlq_calls.lock().unwrap().entry(item.id).or_default() += 1;
        let mut rem = self.fail_remaining.lock().unwrap();
        if let Some(left) = rem.get_mut(&item.id)
            && *left > 0
        {
            *left -= 1;
            return Err(format!("transient dlq failure for {}", item.id));
        }
        self.delivered.lock().unwrap().push(item.id);
        Ok(())
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("kxed-k051-{tag}-{nanos}"))
}

async fn verify_dead_letter_retry_without_reinvoking_main_sink(mode: DiskSpoolMode) {
    let dir = temp_dir(match mode {
        DiskSpoolMode::Jsonl => "jsonl-retry",
        DiskSpoolMode::Sqlite => "sqlite-retry",
    });
    let sink_calls = Arc::new(Mutex::new(HashMap::new()));
    let accepted = Arc::new(Mutex::new(Vec::new()));
    let dlq_calls = Arc::new(Mutex::new(HashMap::new()));
    let delivered = Arc::new(Mutex::new(Vec::new()));
    let mut fail_map = HashMap::new();
    fail_map.insert(102_u64, 10_usize);
    let fail_remaining = Arc::new(Mutex::new(fail_map));

    let spec = BatchPipelineSpec::new(
        "k051_retry",
        CountingSink {
            sink_calls: Arc::clone(&sink_calls),
            accepted: Arc::clone(&accepted),
        },
    )
    .with_json_codec()
    .with_dead_letter(FlakyDeadLetter {
        fail_remaining: Arc::clone(&fail_remaining),
        dlq_calls: Arc::clone(&dlq_calls),
        delivered: Arc::clone(&delivered),
    });

    let options = DiskSpoolOptions::new(&dir)
        .with_mode(mode)
        .with_group_commit_window(Duration::from_millis(2))
        .with_live_pace(16, 65_536, Duration::from_millis(500));
    let config = BatchIngestConfig {
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(15),
        drain_timeout: Duration::from_secs(5),
        dead_letter_policy: DeadLetterPolicy::RequireSink,
        ..Default::default()
    };

    let pipeline =
        DiskSpoolPipeline::spawn(config, options, &spec, AppCtx::new(AppState::default()))
            .await
            .unwrap();
    let started = Instant::now();
    pipeline
        .enqueue_batch(
            vec![
                Record {
                    id: 101,
                    fatal: true,
                },
                Record {
                    id: 102,
                    fatal: true,
                },
                Record {
                    id: 103,
                    fatal: true,
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();

    // 在 102 重试期间再入队 201（正常记录），验证不被阻塞
    pipeline
        .enqueue_batch(
            vec![Record {
                id: 201,
                fatal: false,
            }],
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

    {
        let calls = sink_calls.lock().unwrap();
        assert_eq!(calls.get(&101), Some(&1));
        assert_eq!(
            calls.get(&102),
            Some(&1),
            "102 不得重调已返回 Fatal 的主写入"
        );
        assert_eq!(calls.get(&103), Some(&1));
        assert_eq!(calls.get(&201), Some(&1));

        let dlq = dlq_calls.lock().unwrap();
        assert_eq!(dlq.get(&101), Some(&1));
        assert_eq!(dlq.get(&102), Some(&11));
        assert_eq!(dlq.get(&103), Some(&1));
    }

    let mut dlq_ids = delivered.lock().unwrap().clone();
    dlq_ids.sort_unstable();
    assert_eq!(dlq_ids, vec![101, 102, 103]);
    assert_eq!(*accepted.lock().unwrap(), vec![201]);
    assert!(
        elapsed >= Duration::from_millis(30),
        "10 次死信退避重试应有真实退避间隔，实际仅 {elapsed:?}"
    );

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

async fn verify_unsettled_dead_letter_survives_restart(mode: DiskSpoolMode) {
    let dir = temp_dir(match mode {
        DiskSpoolMode::Jsonl => "jsonl-recover",
        DiskSpoolMode::Sqlite => "sqlite-recover",
    });
    let delivered = Arc::new(Mutex::new(Vec::new()));
    let config = BatchIngestConfig {
        initial_backoff: Duration::from_millis(15),
        max_backoff: Duration::from_millis(30),
        drain_timeout: Duration::from_millis(120),
        dead_letter_policy: DeadLetterPolicy::RequireSink,
        ..Default::default()
    };
    let make_options = || {
        DiskSpoolOptions::new(&dir)
            .with_mode(mode)
            .with_group_commit_window(Duration::from_millis(2))
            .with_live_pace(16, 65_536, Duration::from_millis(20))
    };

    // 首进程：102 死信持续失败，停机按时返回失败并报未交付数量 1
    {
        let mut fail_map = HashMap::new();
        fail_map.insert(102_u64, usize::MAX);
        let spec = BatchPipelineSpec::new(
            "k051_recover",
            CountingSink {
                sink_calls: Arc::new(Mutex::new(HashMap::new())),
                accepted: Arc::new(Mutex::new(Vec::new())),
            },
        )
        .with_json_codec()
        .with_dead_letter(FlakyDeadLetter {
            fail_remaining: Arc::new(Mutex::new(fail_map)),
            dlq_calls: Arc::new(Mutex::new(HashMap::new())),
            delivered: Arc::clone(&delivered),
        });
        let pipeline = DiskSpoolPipeline::spawn(
            config.clone(),
            make_options(),
            &spec,
            AppCtx::new(AppState::default()),
        )
        .await
        .unwrap();
        pipeline
            .enqueue_batch(
                vec![
                    Record {
                        id: 101,
                        fatal: true,
                    },
                    Record {
                        id: 102,
                        fatal: true,
                    },
                    Record {
                        id: 103,
                        fatal: true,
                    },
                ],
                None,
                None,
            )
            .await
            .unwrap();
        let err = pipeline
            .drain_by(Instant::now() + Duration::from_millis(120))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            BatchIngestError::UndeliveredDeadlineExceeded {
                undelivered_items: 1,
                ..
            }
        ));
    }
    assert_eq!(*delivered.lock().unwrap(), vec![101, 103]);

    // 重启后死信恢复正常：仅恢复未结清的 102，不重送 101、103
    {
        let spec = BatchPipelineSpec::new(
            "k051_recover",
            CountingSink {
                sink_calls: Arc::new(Mutex::new(HashMap::new())),
                accepted: Arc::new(Mutex::new(Vec::new())),
            },
        )
        .with_json_codec()
        .with_dead_letter(FlakyDeadLetter {
            fail_remaining: Arc::new(Mutex::new(HashMap::new())),
            dlq_calls: Arc::new(Mutex::new(HashMap::new())),
            delivered: Arc::clone(&delivered),
        });
        let pipeline = DiskSpoolPipeline::spawn(
            config,
            make_options(),
            &spec,
            AppCtx::new(AppState::default()),
        )
        .await
        .unwrap();
        pipeline.flush().await.unwrap();
        pipeline
            .drain_by(Instant::now() + EVENT_LIMIT)
            .await
            .unwrap();
    }
    assert_eq!(*delivered.lock().unwrap(), vec![101, 103, 102]);

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn k051_jsonl_retries_only_dead_letter_and_recovers_on_restart() {
    verify_dead_letter_retry_without_reinvoking_main_sink(DiskSpoolMode::Jsonl).await;
    verify_unsettled_dead_letter_survives_restart(DiskSpoolMode::Jsonl).await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn k051_sqlite_retries_only_dead_letter_and_recovers_on_restart() {
    verify_dead_letter_retry_without_reinvoking_main_sink(DiskSpoolMode::Sqlite).await;
    verify_unsettled_dead_letter_survives_restart(DiskSpoolMode::Sqlite).await;
}
