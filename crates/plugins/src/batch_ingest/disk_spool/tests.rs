use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::AppCtx;
use serde::{Deserialize, Serialize};

use crate::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchItemOutcome, BatchOutcome,
    BatchPipelineSpec, BatchSink, DeadLetterReason,
};

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TestRecord {
    id: u64,
    kind: String,
}

struct PartialTestSink {
    accepted: Arc<Mutex<Vec<u64>>>,
    retry_once_seen: Arc<AtomicUsize>,
}

#[async_trait]
impl BatchSink<TestRecord> for PartialTestSink {
    async fn flush(&self, _ctx: &AppCtx, _batch: Vec<TestRecord>) -> Result<(), BatchFlushError> {
        Ok(())
    }

    async fn flush_with_outcome(
        &self,
        _ctx: &AppCtx,
        batch: Vec<TestRecord>,
    ) -> Result<BatchOutcome, BatchFlushError> {
        let mut outcomes = Vec::with_capacity(batch.len());
        for record in batch {
            match record.kind.as_str() {
                "ok" => {
                    self.accepted.lock().unwrap().push(record.id);
                    outcomes.push(BatchItemOutcome::Accepted);
                }
                "retry_once" => {
                    if self.retry_once_seen.fetch_add(1, Ordering::SeqCst) == 0 {
                        outcomes.push(BatchItemOutcome::Retryable {
                            message: "transient lock".to_owned(),
                        });
                    } else {
                        self.accepted.lock().unwrap().push(record.id);
                        outcomes.push(BatchItemOutcome::Accepted);
                    }
                }
                "reject" => {
                    outcomes.push(BatchItemOutcome::Rejected {
                        message: "bad schema".to_owned(),
                    });
                }
                _ => outcomes.push(BatchItemOutcome::Accepted),
            }
        }
        Ok(BatchOutcome::Partial(outcomes))
    }
}

struct CaptureDeadLetter {
    records: Arc<Mutex<Vec<(u64, DeadLetterReason)>>>,
}

#[async_trait]
impl BatchDeadLetterSink<TestRecord> for CaptureDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: TestRecord,
        reason: DeadLetterReason,
    ) -> Result<(), String> {
        self.records.lock().unwrap().push((item.id, reason));
        Ok(())
    }
}

fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("kxed-disk-spool-{tag}-{nanos}"))
}

#[tokio::test]
async fn jsonl_disk_spool_recovers_leftovers_skips_corrupt_lines_and_deletes_settled_segments() {
    let dir = unique_temp_dir("jsonl");
    let options = DiskSpoolOptions::new(&dir)
        .with_group_commit_window(Duration::from_millis(2))
        .with_rotate_interval(Duration::from_millis(25));

    let (spool, initial) = JsonlDiskSpool::open(&options).await.unwrap();
    assert_eq!(initial.recovered_items, 0);

    let seqs1 = spool
        .append_batch(vec!["first".to_owned(), "second".to_owned()])
        .await
        .unwrap();
    assert_eq!(seqs1.len(), 2);
    tokio::time::sleep(Duration::from_millis(35)).await;
    let seqs2 = spool.append_batch(vec!["third".to_owned()]).await.unwrap();
    assert_eq!(seqs2.len(), 1);

    spool.settle(&seqs1).await.unwrap();
    assert_eq!(spool.pending_items(), 1);

    // 注入损坏行并模拟重启打开同一目录，验证跳过坏行且恢复未销账记录。
    tokio::fs::write(
        dir.join("spool-corrupt.jsonl"),
        "not-json-line\n{\"seq\":99,\"payload\":\"recovered\"}\n",
    )
    .await
    .unwrap();
    drop(spool);

    let (reopened, report) = JsonlDiskSpool::open(&options).await.unwrap();
    assert_eq!(report.corrupted_lines, 1);
    assert!(report.recovered_items >= 2);
    let peeked = reopened.peek_batch(10, 1024);
    assert!(peeked.iter().any(|rec| rec.payload == "third"));
    assert!(peeked.iter().any(|rec| rec.payload == "recovered"));

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn disk_spool_pipeline_handles_partial_outcomes_and_live_backfill_switching() {
    let dir = unique_temp_dir("pipeline");
    let accepted = Arc::new(Mutex::new(Vec::new()));
    let dead = Arc::new(Mutex::new(Vec::new()));
    let sink = PartialTestSink {
        accepted: Arc::clone(&accepted),
        retry_once_seen: Arc::new(AtomicUsize::new(0)),
    };
    let spec = BatchPipelineSpec::new("edge_events", sink)
        .with_json_codec()
        .with_dead_letter(CaptureDeadLetter {
            records: Arc::clone(&dead),
        });

    let options = DiskSpoolOptions::new(&dir)
        .with_group_commit_window(Duration::from_millis(2))
        .with_backfill_threshold_items(2)
        .with_live_pace(2, 65_536, Duration::from_millis(15))
        .with_backfill_pace(10, 65_536, Duration::from_millis(5));
    assert_eq!(options.delivery_mode_for(2), BatchDeliveryMode::Live);
    assert_eq!(options.delivery_mode_for(3), BatchDeliveryMode::Backfill);

    let config = BatchIngestConfig {
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(20),
        max_retries: 3,
        ..Default::default()
    };

    let pipeline = DiskSpoolPipeline::spawn(
        config,
        options,
        &spec,
        AppCtx::new(kxed_core::plugin::AppState::default()),
    )
        .await
        .unwrap();

    pipeline
        .enqueue_batch(
            vec![
                TestRecord {
                    id: 1,
                    kind: "ok".to_owned(),
                },
                TestRecord {
                    id: 2,
                    kind: "retry_once".to_owned(),
                },
                TestRecord {
                    id: 3,
                    kind: "reject".to_owned(),
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();

    tokio::time::timeout(EVENT_LIMIT, pipeline.flush())
        .await
        .unwrap()
        .unwrap();
    pipeline
        .drain_by(std::time::Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    let mut got = accepted.lock().unwrap().clone();
    got.sort_unstable();
    assert_eq!(got, vec![1, 2]);
    {
        let dead_rows = dead.lock().unwrap();
        assert_eq!(dead_rows.len(), 1);
        assert_eq!(dead_rows[0].0, 3);
    }

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_disk_spool_persists_settles_recovers_and_prunes_in_order() {
    let dir = unique_temp_dir("sqlite");
    let spool = SqliteDiskSpool::open(&dir, "events.sqlite").await.unwrap();
    let seqs = spool
        .append_batch(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()])
        .await
        .unwrap();
    assert_eq!(seqs.len(), 3);

    let batch = spool.peek_batch(2, 1024).await.unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].payload, "a");
    assert_eq!(batch[1].payload, "b");

    spool.settle(&[batch[0].seq]).await.unwrap();
    assert_eq!(spool.pending_stats().await.unwrap().0, 2);
    assert_eq!(spool.prune_delivered().await.unwrap(), 1);
    drop(spool);

    let reopened = SqliteDiskSpool::open(&dir, "events.sqlite").await.unwrap();
    let rest = reopened.peek_batch(10, 1024).await.unwrap();
    assert_eq!(
        rest.into_iter().map(|r| r.payload).collect::<Vec<_>>(),
        vec!["b".to_owned(), "c".to_owned()]
    );
    let _ = tokio::fs::remove_dir_all(&dir).await;
}
