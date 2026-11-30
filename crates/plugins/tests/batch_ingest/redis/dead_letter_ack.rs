//! Redis Streams 死信落盘与 `XACK` 顺序以及无 DLQ 防丢策略集成测试。

use crate::support::{OrderDeadLetter, OrderEvent, OrderSink, SimulatedRedisStream};
use async_trait::async_trait;
use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::AppCtx;
use kxed_plugins::batch_ingest::{
    BatchFlushError, BatchIngestConfig, BatchPipelineSpec, BatchSink, DeadLetterKind,
    DeadLetterPolicy, RedisStreamPipeline,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn ack_redis_config() -> BatchIngestConfig {
    let mut cfg = BatchIngestConfig::default();
    cfg.max_batch_items = 4;
    cfg.flush_interval = Duration::from_millis(15);
    cfg.redis_poll_interval = Duration::from_millis(10);
    cfg.redis_claim_idle_timeout = Duration::from_secs(60);
    cfg.redis_stream_max_len = 500;
    cfg
}

#[derive(Clone, Default)]
struct FatalOrderSink {
    attempts: Arc<AtomicUsize>,
}

#[async_trait]
impl BatchSink<OrderEvent> for FatalOrderSink {
    async fn flush(&self, _ctx: &AppCtx, _batch: Vec<OrderEvent>) -> Result<(), BatchFlushError> {
        self.attempts.fetch_add(1, Ordering::AcqRel);
        Err(BatchFlushError::fatal("downstream table removed"))
    }
}

#[tokio::test]
async fn dead_letter_write_failure_prevents_xack_until_retry_succeeds() {
    let transport = Arc::new(SimulatedRedisStream::default());
    let sink = OrderSink::default();
    let dlq = OrderDeadLetter::default();
    dlq.set_fail_writes(true);

    let spec = BatchPipelineSpec::new("orders", sink.clone())
        .with_json_codec()
        .with_dead_letter(dlq.clone());
    let pipeline = RedisStreamPipeline::spawn_with_transport(
        ack_redis_config(),
        transport.clone(),
        Some("node-dlq".to_owned()),
        &spec,
        AppCtx::new(AppState::default()),
    )
    .unwrap();

    pipeline
        .enqueue_batch(
            vec![
                OrderEvent {
                    id: 1,
                    poisoned: false,
                },
                OrderEvent {
                    id: 2,
                    poisoned: true,
                },
                OrderEvent {
                    id: 3,
                    poisoned: false,
                },
                OrderEvent {
                    id: 4,
                    poisoned: false,
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();

    let deadline = Instant::now() + EVENT_LIMIT;
    while (transport.acked_count() < 3 || dlq.attempts() == 0) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(transport.acked_count(), 3);
    assert_eq!(transport.pending_len(), 1);
    assert!(dlq.items.lock().is_empty());

    // 恢复死信写入并老化 PEL 记录，触发 XAUTOCLAIM 接管重试直至死信落盘成功后再 XACK。
    dlq.set_fail_writes(false);
    transport.age_pending_entries(Duration::from_secs(120));

    let reclaim_deadline = Instant::now() + EVENT_LIMIT;
    while transport.acked_count() < 4 && Instant::now() < reclaim_deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pipeline
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    let mut flushed = sink.flushed.lock().clone();
    flushed.sort_unstable();
    assert_eq!(flushed, vec![1, 3, 4]);
    assert_eq!(transport.pending_len(), 0);
    assert_eq!(transport.acked_count(), 4);
    assert_eq!(*dlq.items.lock(), vec![(2, DeadLetterKind::Poisoned)]);
    assert_eq!(*dlq.record_ids.lock(), vec![Some("2-0".to_owned())]);
}

#[tokio::test]
async fn require_sink_policy_withholds_xack_for_poisoned_and_fatal_without_dlq() {
    let poisoned_transport = Arc::new(SimulatedRedisStream::default());
    let poisoned_sink = OrderSink::default();
    let mut cfg = ack_redis_config();
    cfg.dead_letter_policy = DeadLetterPolicy::RequireSink;

    let poisoned_spec = BatchPipelineSpec::new("orders", poisoned_sink.clone()).with_json_codec();
    let poisoned_pipe = RedisStreamPipeline::spawn_with_transport(
        cfg.clone(),
        poisoned_transport.clone(),
        Some("node-no-dlq-poison".to_owned()),
        &poisoned_spec,
        AppCtx::new(AppState::default()),
    )
    .unwrap();
    poisoned_pipe
        .enqueue_batch(
            vec![
                OrderEvent {
                    id: 1,
                    poisoned: false,
                },
                OrderEvent {
                    id: 2,
                    poisoned: true,
                },
                OrderEvent {
                    id: 3,
                    poisoned: false,
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();

    let deadline = Instant::now() + EVENT_LIMIT;
    while poisoned_transport.acked_count() < 2 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    poisoned_pipe
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    let mut flushed = poisoned_sink.flushed.lock().clone();
    flushed.sort_unstable();
    assert_eq!(flushed, vec![1, 3]);
    assert_eq!(poisoned_transport.acked_count(), 2);
    assert_eq!(poisoned_transport.pending_len(), 1);

    let fatal_transport = Arc::new(SimulatedRedisStream::default());
    let fatal_sink = FatalOrderSink::default();
    let fatal_spec = BatchPipelineSpec::new("orders", fatal_sink.clone()).with_json_codec();
    let fatal_pipe = RedisStreamPipeline::spawn_with_transport(
        cfg,
        fatal_transport.clone(),
        Some("node-no-dlq-fatal".to_owned()),
        &fatal_spec,
        AppCtx::new(AppState::default()),
    )
    .unwrap();
    fatal_pipe
        .enqueue_batch(
            vec![
                OrderEvent {
                    id: 10,
                    poisoned: false,
                },
                OrderEvent {
                    id: 11,
                    poisoned: false,
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();

    let fatal_deadline = Instant::now() + EVENT_LIMIT;
    while fatal_sink.attempts.load(Ordering::Acquire) == 0 && Instant::now() < fatal_deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    fatal_pipe
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    assert_eq!(fatal_transport.acked_count(), 0);
    assert_eq!(fatal_transport.pending_len(), 2);
}
