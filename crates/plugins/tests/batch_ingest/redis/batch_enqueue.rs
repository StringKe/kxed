//! Redis Streams 批量原子入队与背压集成测试：单次原子写入、超限不裁旧记录与 `Wait` 释放恢复。

use crate::support::{OrderEvent, OrderSink, SimulatedRedisStream};
use async_trait::async_trait;
use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::AppCtx;
use kxed_plugins::batch_ingest::{
    BackpressurePolicy, BatchFlushError, BatchIngestConfig, BatchIngestError, BatchPipelineSpec,
    BatchSink, RedisStreamPipeline,
};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

fn batch_redis_config() -> BatchIngestConfig {
    let mut cfg = BatchIngestConfig::default();
    cfg.max_batch_items = 4;
    cfg.flush_interval = Duration::from_millis(15);
    cfg.redis_poll_interval = Duration::from_millis(10);
    cfg.redis_claim_idle_timeout = Duration::from_secs(60);
    cfg.redis_stream_max_len = 500;
    cfg
}

#[derive(Clone)]
struct GatedOrderSink {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    released: Arc<AtomicBool>,
    flushed: Arc<Mutex<Vec<u64>>>,
}

impl GatedOrderSink {
    fn new() -> Self {
        Self {
            entered: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
            released: Arc::new(AtomicBool::new(false)),
            flushed: Arc::new(Mutex::new(Vec::new())),
        }
    }

    async fn wait_entered(&self) {
        tokio::time::timeout(EVENT_LIMIT, self.entered.notified())
            .await
            .expect("gated sink should start flush");
    }

    fn release(&self) {
        self.released.store(true, Ordering::Release);
        self.release.notify_waiters();
    }
}

#[async_trait]
impl BatchSink<OrderEvent> for GatedOrderSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<OrderEvent>) -> Result<(), BatchFlushError> {
        self.entered.notify_waiters();
        while !self.released.load(Ordering::Acquire) {
            self.release.notified().await;
        }
        self.flushed
            .lock()
            .extend(batch.into_iter().map(|item| item.id));
        Ok(())
    }
}

#[tokio::test]
async fn enqueue_batch_writes_multiple_records_in_single_atomic_call_without_trimming_on_overflow()
{
    let transport = Arc::new(SimulatedRedisStream::default());
    let sink = OrderSink::default();
    let mut cfg = batch_redis_config();
    cfg.redis_stream_max_len = 5;
    cfg.backpressure = BackpressurePolicy::Reject;

    let spec = BatchPipelineSpec::new("orders", sink.clone()).with_json_codec();
    let pipeline = RedisStreamPipeline::spawn_with_transport(
        cfg,
        transport.clone(),
        Some("node-batch".to_owned()),
        &spec,
        AppCtx::new(AppState::default()),
    )
    .unwrap();

    let first_batch: Vec<OrderEvent> = (1..=4)
        .map(|id| OrderEvent {
            id,
            poisoned: false,
        })
        .collect();
    pipeline
        .enqueue_batch(first_batch, None, None)
        .await
        .unwrap();
    assert_eq!(transport.batch_add_calls(), 1);
    assert_eq!(transport.single_add_calls(), 0);
    assert_eq!(transport.stream_len(), 4);

    // 4 + 2 > 5，整批应原子拒绝，不得写入半批或裁掉头部未消费记录。
    let overflow_batch = vec![
        OrderEvent {
            id: 5,
            poisoned: false,
        },
        OrderEvent {
            id: 6,
            poisoned: false,
        },
    ];
    let err = pipeline
        .enqueue_batch(overflow_batch, None, None)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        BatchIngestError::Overloaded {
            buffered_items: 4,
            ..
        }
    ));
    assert_eq!(transport.batch_add_calls(), 2);
    assert_eq!(transport.stream_len(), 4);

    let deadline = Instant::now() + EVENT_LIMIT;
    while transport.acked_count() < 4 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pipeline
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    let mut flushed = sink.flushed.lock().clone();
    flushed.sort_unstable();
    assert_eq!(flushed, vec![1, 2, 3, 4]);
}

#[tokio::test]
async fn enqueue_batch_wait_backpressure_unblocks_after_xack_frees_capacity() {
    let transport = Arc::new(SimulatedRedisStream::with_delete_on_ack());
    let sink = GatedOrderSink::new();
    let mut cfg = batch_redis_config();
    cfg.max_batch_items = 2;
    cfg.redis_stream_max_len = 2;
    cfg.backpressure = BackpressurePolicy::Wait;
    cfg.wait_timeout = EVENT_LIMIT;

    let spec = BatchPipelineSpec::new("orders", sink.clone()).with_json_codec();
    let pipeline = Arc::new(
        RedisStreamPipeline::spawn_with_transport(
            cfg,
            transport.clone(),
            Some("node-wait".to_owned()),
            &spec,
            AppCtx::new(AppState::default()),
        )
        .unwrap(),
    );

    pipeline
        .enqueue_batch(
            vec![
                OrderEvent {
                    id: 1,
                    poisoned: false,
                },
                OrderEvent {
                    id: 2,
                    poisoned: false,
                },
            ],
            None,
            None,
        )
        .await
        .unwrap();
    sink.wait_entered().await;
    assert_eq!(transport.stream_len(), 2);

    let waiter = {
        let pipeline = Arc::clone(&pipeline);
        tokio::spawn(async move {
            pipeline
                .enqueue_batch(
                    vec![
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
        })
    };
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(!waiter.is_finished());

    sink.release();
    tokio::time::timeout(EVENT_LIMIT, waiter)
        .await
        .expect("waiter should complete once XACK frees capacity")
        .unwrap()
        .unwrap();

    let deadline = Instant::now() + EVENT_LIMIT;
    while transport.acked_count() < 4 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pipeline
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    let mut flushed = sink.flushed.lock().clone();
    flushed.sort_unstable();
    assert_eq!(flushed, vec![1, 2, 3, 4]);
    assert_eq!(transport.stream_len(), 0);
}
