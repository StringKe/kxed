use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;
use serde::{Deserialize, Serialize};

use crate::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchIngestError, BatchPipelineSpec,
    BatchSink, DeadLetterPolicy, DeadLetterReason,
};

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct EventItem {
    id: u64,
}

struct RecordingSink {
    ids: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchSink<EventItem> for RecordingSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<EventItem>) -> Result<(), BatchFlushError> {
        self.ids
            .lock()
            .unwrap()
            .extend(batch.into_iter().map(|item| item.id));
        Ok(())
    }
}

struct FatalSink;

#[async_trait]
impl BatchSink<EventItem> for FatalSink {
    async fn flush(&self, _ctx: &AppCtx, _batch: Vec<EventItem>) -> Result<(), BatchFlushError> {
        Err(BatchFlushError::fatal("always fatal"))
    }
}

struct FailIdsDeadLetter {
    fail_ids: Vec<u64>,
    delivered: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchDeadLetterSink<EventItem> for FailIdsDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: EventItem,
        _reason: DeadLetterReason,
    ) -> Result<(), String> {
        if self.fail_ids.contains(&item.id) {
            return Err(format!("dlq rejected {}", item.id));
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
    std::env::temp_dir().join(format!("kxed-k045-{tag}-{nanos}"))
}

async fn run_restart_cycle(dir: &std::path::Path, mode: DiskSpoolMode) {
    let ids = Arc::new(Mutex::new(Vec::new()));
    let config = BatchIngestConfig {
        drain_timeout: Duration::from_secs(2),
        ..Default::default()
    };

    // 首实例写入 101、102、103 并正常排空停机
    {
        let spec = BatchPipelineSpec::new(
            "k045_restart",
            RecordingSink {
                ids: Arc::clone(&ids),
            },
        )
        .with_json_codec();
        let options = DiskSpoolOptions::new(dir)
            .with_mode(mode)
            .with_group_commit_window(Duration::from_millis(2))
            .with_live_pace(16, 65_536, Duration::from_millis(10));
        let pipeline = DiskSpoolPipeline::spawn(
            config.clone(),
            options,
            &spec,
            AppCtx::new(AppState::default()),
        )
        .await
        .unwrap();
        pipeline
            .enqueue_batch(
                vec![
                    EventItem { id: 101 },
                    EventItem { id: 102 },
                    EventItem { id: 103 },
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
    }
    assert_eq!(*ids.lock().unwrap(), vec![101, 102, 103]);

    // 第二、第三实例零入队重启，不得重复投递
    for _ in 0..2 {
        let spec = BatchPipelineSpec::new(
            "k045_restart",
            RecordingSink {
                ids: Arc::clone(&ids),
            },
        )
        .with_json_codec();
        let options = DiskSpoolOptions::new(dir)
            .with_mode(mode)
            .with_group_commit_window(Duration::from_millis(2))
            .with_live_pace(16, 65_536, Duration::from_millis(10));
        let pipeline = DiskSpoolPipeline::spawn(
            config.clone(),
            options,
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
        assert_eq!(*ids.lock().unwrap(), vec![101, 102, 103]);
    }
}

#[tokio::test]
async fn k045_jsonl_and_sqlite_do_not_redeliver_after_clean_shutdown() {
    let jsonl_dir = temp_dir("clean-jsonl");
    run_restart_cycle(&jsonl_dir, DiskSpoolMode::Jsonl).await;
    let _ = tokio::fs::remove_dir_all(&jsonl_dir).await;

    #[cfg(feature = "seaorm-sqlite")]
    {
        let sqlite_dir = temp_dir("clean-sqlite");
        run_restart_cycle(&sqlite_dir, DiskSpoolMode::Sqlite).await;
        let _ = tokio::fs::remove_dir_all(&sqlite_dir).await;
    }
}

#[tokio::test]
async fn k045_jsonl_rotation_idle_and_post_rotate_append_do_not_redeliver() {
    for append_after_idle in [false, true] {
        let dir = temp_dir(if append_after_idle {
            "rotate-append"
        } else {
            "rotate-idle"
        });
        let ids = Arc::new(Mutex::new(Vec::new()));
        let config = BatchIngestConfig {
            drain_timeout: Duration::from_secs(2),
            ..Default::default()
        };
        let make_options = || {
            DiskSpoolOptions::new(&dir)
                .with_group_commit_window(Duration::from_millis(2))
                .with_rotate_interval(Duration::from_millis(20))
                .with_live_pace(16, 65_536, Duration::from_millis(10))
        };

        {
            let spec = BatchPipelineSpec::new(
                "k045_rotate",
                RecordingSink {
                    ids: Arc::clone(&ids),
                },
            )
            .with_json_codec();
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
                        EventItem { id: 101 },
                        EventItem { id: 102 },
                        EventItem { id: 103 },
                    ],
                    None,
                    None,
                )
                .await
                .unwrap();
            pipeline.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
            if append_after_idle {
                pipeline
                    .enqueue_batch(vec![EventItem { id: 104 }], None, None)
                    .await
                    .unwrap();
                pipeline.flush().await.unwrap();
            }
            pipeline
                .drain_by(Instant::now() + EVENT_LIMIT)
                .await
                .unwrap();
        }

        let expected = if append_after_idle {
            vec![101, 102, 103, 104]
        } else {
            vec![101, 102, 103]
        };
        assert_eq!(*ids.lock().unwrap(), expected);

        let spec = BatchPipelineSpec::new(
            "k045_rotate",
            RecordingSink {
                ids: Arc::clone(&ids),
            },
        )
        .with_json_codec();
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
        assert_eq!(*ids.lock().unwrap(), expected);

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}

#[tokio::test]
async fn k045_jsonl_partial_settled_shutdown_redelivers_only_unsettled_records() {
    let dir = temp_dir("partial-settled");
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
            .with_group_commit_window(Duration::from_millis(2))
            .with_live_pace(16, 65_536, Duration::from_millis(10))
    };

    // 101 结清，102、103 死信失败后走正常停机超时（触发 compact_settled）
    {
        let spec = BatchPipelineSpec::new("k045_partial", FatalSink)
            .with_json_codec()
            .with_dead_letter(FailIdsDeadLetter {
                fail_ids: vec![102, 103],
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
                    EventItem { id: 101 },
                    EventItem { id: 102 },
                    EventItem { id: 103 },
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
                undelivered_items: 2,
                ..
            }
        ));
    }
    assert_eq!(*delivered.lock().unwrap(), vec![101]);

    // 重启后死信恢复，仅重投未结清的 102、103，不得重投 101
    {
        let spec = BatchPipelineSpec::new("k045_partial", FatalSink)
            .with_json_codec()
            .with_dead_letter(FailIdsDeadLetter {
                fail_ids: Vec::new(),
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
    assert_eq!(*delivered.lock().unwrap(), vec![101, 102, 103]);

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn k045_jsonl_compact_and_crash_recovery_preserve_unsettled_and_clean_tmp() {
    for settled_count in 0..=3 {
        let dir = temp_dir(&format!("compact-{settled_count}"));
        let options =
            DiskSpoolOptions::new(&dir).with_group_commit_window(Duration::from_millis(2));
        let (spool, _) = JsonlDiskSpool::open(&options).await.unwrap();
        let seqs = spool
            .append_batch(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()])
            .await
            .unwrap();
        if settled_count > 0 {
            spool.settle(&seqs[..settled_count]).await.unwrap();
        }
        spool.compact().await.unwrap();
        drop(spool);

        // 注入残留 .tmp 文件，验证重启恢复自动清理且不影响未结清记录
        tokio::fs::write(dir.join("spool-orphan.jsonl.tmp"), "partial")
            .await
            .unwrap();

        let (reopened, _) = JsonlDiskSpool::open(&options).await.unwrap();
        let remaining: Vec<String> = reopened
            .peek_batch(10, 4096)
            .into_iter()
            .map(|r| r.payload)
            .collect();
        let expected: Vec<String> = ["a", "b", "c"][settled_count..]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(remaining, expected);
        assert!(!dir.join("spool-orphan.jsonl.tmp").exists());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}

async fn list_tmp_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut entries = tokio::fs::read_dir(dir).await.unwrap();
    while let Some(entry) = entries.next_entry().await.unwrap() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".jsonl.tmp"))
        {
            out.push(path);
        }
    }
    out
}

#[tokio::test]
async fn jsonl_compact_failure_cleans_tmp_and_preserves_original_segment() {
    use super::jsonl_writer::rewrite_segment_atomic;

    let dir = temp_dir("compact-fail-cleanup");
    let options = DiskSpoolOptions::new(&dir).with_group_commit_window(Duration::from_millis(2));
    let (spool, _) = JsonlDiskSpool::open(&options).await.unwrap();
    let seqs = spool
        .append_batch(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()])
        .await
        .unwrap();
    spool.settle(&seqs[..1]).await.unwrap();

    let mut entries = tokio::fs::read_dir(&dir).await.unwrap();
    let mut segment_path = None;
    while let Some(entry) = entries.next_entry().await.unwrap() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            segment_path = Some(path);
            break;
        }
    }
    let segment_path = segment_path.expect("active jsonl segment should exist");
    let original_bytes = tokio::fs::read(&segment_path).await.unwrap();
    let rows = vec![(seqs[1], "b".to_owned()), (seqs[2], "c".to_owned())];

    for (fail_stage, expected_err) in [
        ("write", "write compact temp"),
        ("flush", "flush compact temp"),
        ("sync", "sync compact temp"),
        ("rename", "replace compacted spool"),
    ] {
        let err = rewrite_segment_atomic(&segment_path, &rows, Some(fail_stage))
            .await
            .unwrap_err();
        assert!(
            err.contains(expected_err),
            "unexpected error for {fail_stage}: {err}"
        );
        assert!(
            list_tmp_files(&dir).await.is_empty(),
            "leftover .jsonl.tmp after {fail_stage}"
        );
        assert_eq!(
            tokio::fs::read(&segment_path).await.unwrap(),
            original_bytes,
            "original segment changed after {fail_stage}"
        );
    }

    // 真实文件系统 rename 失败（目标路径为目录），验证同样零残留 .jsonl.tmp
    let blocked_target = dir.join("spool-blocked.jsonl");
    tokio::fs::create_dir_all(&blocked_target).await.unwrap();
    let marker = blocked_target.join("keep");
    tokio::fs::write(&marker, b"ok").await.unwrap();
    let err = rewrite_segment_atomic(&blocked_target, &rows, None)
        .await
        .unwrap_err();
    assert!(err.contains("replace compacted spool"), "unexpected: {err}");
    assert!(list_tmp_files(&dir).await.is_empty());
    assert_eq!(tokio::fs::read(&marker).await.unwrap(), b"ok");
    tokio::fs::remove_dir_all(&blocked_target).await.unwrap();

    // 原段完好且后续正常 compact 与重启恢复均正确
    spool.compact().await.unwrap();
    drop(spool);
    assert!(list_tmp_files(&dir).await.is_empty());

    let (reopened, _) = JsonlDiskSpool::open(&options).await.unwrap();
    let remaining: Vec<String> = reopened
        .peek_batch(10, 4096)
        .into_iter()
        .map(|r| r.payload)
        .collect();
    assert_eq!(remaining, vec!["b".to_owned(), "c".to_owned()]);
    let _ = tokio::fs::remove_dir_all(&dir).await;
}
