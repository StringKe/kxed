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
    for used in 1..=6 {
        for free in 0..=3 {
            check_batch_capacity(used, free).await;
        }
    }
}

async fn check_batch_capacity(used: usize, free: usize) {
    let transport = Arc::new(SimulatedRedisStream::default());
    let sink = OrderSink::default();
    let mut cfg = batch_redis_config();
    cfg.redis_stream_max_len = used + free;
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
    let batch = |start: usize, len: usize| {
        (start..start + len)
            .map(|id| OrderEvent {
                id: id as u64,
                poisoned: false,
            })
            .collect()
    };
    pipeline
        .enqueue_batch(batch(1, used), None, None)
        .await
        .unwrap();
    assert_eq!(transport.stream_len(), used);
    assert_eq!(transport.batch_add_calls(), 1);

    let err = pipeline
        .enqueue_batch(batch(100, free + 1), None, None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, BatchIngestError::Overloaded { buffered_items, .. } if buffered_items == used)
    );
    assert_eq!(transport.stream_len(), used);
    assert_eq!(transport.batch_add_calls(), 2);

    pipeline
        .enqueue_batch(batch(used + 1, free), None, None)
        .await
        .unwrap();
    assert_eq!(transport.batch_add_calls(), 2 + usize::from(free != 0));
    assert_eq!(transport.single_add_calls(), 0);
    assert_eq!(transport.stream_len(), used + free);
    tokio::time::timeout(EVENT_LIMIT, async {
        while transport.acked_count() < used + free {
            pipeline.flush().await.unwrap();
        }
    })
    .await
    .unwrap();
    pipeline
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();
    assert_eq!(transport.acked_count(), used + free);
    let mut flushed = sink.flushed.lock().clone();
    flushed.sort_unstable();
    assert_eq!(flushed, (1..=(used + free) as u64).collect::<Vec<_>>());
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

#[tokio::test]
async fn competing_batches_share_capacity_without_partial_writes() {
    for width in 1..=4 {
        for capacity in width..2 * width {
            check_competing_batches(width, capacity).await;
        }
    }
}

async fn check_competing_batches(width: usize, capacity: usize) {
    let mut stream = SimulatedRedisStream::default();
    stream.append_gate = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let transport = Arc::new(stream);
    let sink = OrderSink::default();
    let mut cfg = batch_redis_config();
    cfg.redis_stream_max_len = capacity;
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
    let batch = |start| {
        (start..start + width as u64)
            .map(|id| OrderEvent {
                id,
                poisoned: false,
            })
            .collect()
    };
    let results = tokio::time::timeout(EVENT_LIMIT, async {
        tokio::join!(
            pipeline.enqueue_batch(batch(1), None, None),
            pipeline.enqueue_batch(batch(101), None, None)
        )
    })
    .await
    .unwrap();
    pipeline
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();

    let (start, rejected) = match results {
        (Ok(()), Err(error)) => (1, error),
        (Err(error), Ok(())) => (101, error),
        other => panic!("width={width}, capacity={capacity}, {other:?}"),
    };
    assert!(matches!(
        rejected,
        BatchIngestError::Overloaded { buffered_items, .. } if buffered_items == width
    ));
    assert_eq!(transport.acked_count(), width);
    let mut delivered = sink.flushed.lock().clone();
    delivered.sort_unstable();
    assert_eq!(delivered, (start..start + width as u64).collect::<Vec<_>>());
}
