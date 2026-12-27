//! 多实例 Redis Streams 接管与背压测试：XADD MAXLEN ~、XGROUP CREATE、XREADGROUP、XAUTOCLAIM 崩溃接管与 XACK。

use crate::support::{OrderDeadLetter, OrderEvent, OrderSink, SimulatedRedisStream};
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::batch_ingest::{
    BackpressurePolicy, BatchIngestConfig, BatchIngestError, BatchPipelineSpec, DeadLetterKind,
    RedisStreamPipeline,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn fast_redis_config() -> BatchIngestConfig {
    let mut cfg = BatchIngestConfig::default();
    cfg.max_batch_items = 4;
    cfg.flush_interval = Duration::from_millis(20);
    cfg.redis_poll_interval = Duration::from_millis(10);
    cfg.redis_claim_idle_timeout = Duration::from_millis(100);
    cfg.redis_stream_max_len = 500;
    cfg
}

#[tokio::test]
async fn surviving_node_autoclaims_crashed_node_pending_messages_and_acks_all() {
    let transport = Arc::new(SimulatedRedisStream::default());
    let sink_b = OrderSink::default();
    let dlq_b = OrderDeadLetter::default();
    let ctx = AppCtx::new(AppState::default());
    let cfg = fast_redis_config();

    for id in 1..=6 {
        let payload = serde_json::to_string(&OrderEvent {
            id,
            poisoned: id == 4,
        })
        .unwrap();
        let mut fields = BTreeMap::new();
        fields.insert("v".to_owned(), "1".to_owned());
        fields.insert("payload".to_owned(), payload);
        fields.insert("bytes".to_owned(), "32".to_owned());
        transport.inject_raw(fields);
    }
    let mut corrupt = BTreeMap::new();
    corrupt.insert("v".to_owned(), "1".to_owned());
    corrupt.insert("payload".to_owned(), "{not-json".to_owned());
    transport.inject_raw(corrupt);

    let held_by_crashed_a = transport.simulate_crashed_consumer_read("node-a-crashed", 5);
    assert_eq!(held_by_crashed_a.len(), 5);
    assert_eq!(transport.pending_len(), 5);
    transport.age_pending_entries(Duration::from_secs(5));

    let spec = BatchPipelineSpec::new("orders", sink_b.clone())
        .with_json_codec()
        .with_dead_letter(dlq_b.clone());
    let node_b = RedisStreamPipeline::spawn_with_transport(
        cfg,
        transport.clone(),
        Some("node-b-survivor".to_owned()),
        &spec,
        ctx,
    )
    .unwrap();

    node_b
        .enqueue_batch(
            vec![OrderEvent {
                id: 7,
                poisoned: false,
            }],
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(transport.last_max_len(), Some(500));

    let deadline = Instant::now() + EVENT_LIMIT;
    while transport.acked_count() < 8 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(transport.is_group_created());

    node_b.begin_drain();
    let rejected = node_b
        .enqueue_batch(
            vec![OrderEvent {
                id: 8,
                poisoned: false,
            }],
            None,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(rejected, BatchIngestError::Draining { .. }));
    node_b.drain_by(Instant::now() + EVENT_LIMIT).await.unwrap();

    let mut flushed = sink_b.flushed.lock().clone();
    flushed.sort_unstable();
    assert_eq!(flushed, vec![1, 2, 3, 5, 6, 7]);
    assert_eq!(*dlq_b.items.lock(), vec![(4, DeadLetterKind::Poisoned)]);
    assert_eq!(transport.pending_len(), 0);
    assert_eq!(transport.acked_count(), 8);
}

#[tokio::test]
async fn redis_stream_reject_backpressure_enforces_max_stream_len() {
    let transport = Arc::new(SimulatedRedisStream::default());
    for id in 1..=2 {
        let mut fields = BTreeMap::new();
        fields.insert("v".to_owned(), "1".to_owned());
        fields.insert(
            "payload".to_owned(),
            serde_json::to_string(&OrderEvent {
                id,
                poisoned: false,
            })
            .unwrap(),
        );
        transport.inject_raw(fields);
    }

    let mut cfg = fast_redis_config();
    cfg.redis_stream_max_len = 2;
    cfg.backpressure = BackpressurePolicy::Reject;
    let spec = BatchPipelineSpec::new("orders", OrderSink::default()).with_json_codec();
    let pipeline = RedisStreamPipeline::spawn_with_transport(
        cfg,
        transport,
        Some("node-c".to_owned()),
        &spec,
        AppCtx::new(AppState::default()),
    )
    .unwrap();

    let err = pipeline
        .enqueue_batch(
            vec![OrderEvent {
                id: 3,
                poisoned: false,
            }],
            None,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, BatchIngestError::Overloaded { .. }));
    pipeline
        .drain_by(Instant::now() + EVENT_LIMIT)
        .await
        .unwrap();
}

#[tokio::test]
async fn retiring_redis_stream_pipeline_does_not_claim_or_read_new_messages() {
    let transport = Arc::new(SimulatedRedisStream::default());
    let sink = OrderSink::default();
    let spec = BatchPipelineSpec::new("orders", sink.clone()).with_json_codec();
    let mut cfg = fast_redis_config();
    cfg.redis_poll_interval = Duration::from_millis(10);
    cfg.redis_claim_idle_timeout = Duration::from_millis(100);
    let pipeline = RedisStreamPipeline::spawn_with_transport(
        cfg,
        transport.clone(),
        Some("retiring".to_owned()),
        &spec,
        AppCtx::new(AppState::default()),
    )
    .unwrap();

    pipeline.begin_drain();
    assert!(pipeline.is_draining());
    assert!(!transport.is_group_created());

    for id in 1..=2 {
        let mut fields = BTreeMap::new();
        fields.insert("v".to_owned(), "1".to_owned());
        fields.insert("bytes".to_owned(), "32".to_owned());
        fields.insert(
            "payload".to_owned(),
            serde_json::to_string(&OrderEvent {
                id,
                poisoned: false,
            })
            .unwrap(),
        );
        transport.inject_raw(fields);
    }
    transport.simulate_crashed_consumer_read("other", 1);
    transport.age_pending_entries(Duration::from_secs(5));

    pipeline
        .drain_by(Instant::now() + Duration::from_secs(2))
        .await
        .unwrap();
    assert!(
        sink.flushed.lock().is_empty(),
        "retiring pipeline must not flush newly arrived or autoclaimed entries: {:?}",
        *sink.flushed.lock()
    );
    assert_eq!(
        transport.acked_count(),
        0,
        "retiring pipeline must not claim or ack shared stream entries"
    );
}

#[tokio::test]
async fn redis_stream_pipeline_pauses_and_resumes_with_background_drain() {
    let transport = Arc::new(SimulatedRedisStream::default());
    let sink = OrderSink::default();
    let drain = kxed_core::plugin::BackgroundDrain::new();
    let state = AppState::default();
    state.insert("test", drain.clone()).unwrap();

    let spec = BatchPipelineSpec::new("orders", sink.clone()).with_json_codec();
    let mut cfg = fast_redis_config();
    cfg.redis_poll_interval = Duration::from_millis(10);
    cfg.redis_claim_idle_timeout = Duration::from_millis(100);
    let pipeline = RedisStreamPipeline::spawn_with_transport(
        cfg,
        transport.clone(),
        Some("bg-drain-node".to_owned()),
        &spec,
        AppCtx::new(state),
    )
    .unwrap();

    drain.begin_drain();
    // 暂停期间外部写入新消息（且业务 enqueue 仍可用），消费循环不得领取。
    pipeline
        .enqueue_batch(
            vec![OrderEvent {
                id: 101,
                poisoned: false,
            }],
            None,
            None,
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(
        sink.flushed.lock().is_empty(),
        "paused pipeline must not consume while background drain is active"
    );

    // 解除预排空后恢复消费。
    assert!(drain.cancel_drain());
    let deadline = Instant::now() + EVENT_LIMIT;
    while transport.acked_count() < 1 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(*sink.flushed.lock(), vec![101]);

    // 不可逆停机锁定后，再次入队的新消息不再由本消费循环领取。
    drain.enter_shutdown();
    pipeline
        .enqueue_batch(
            vec![OrderEvent {
                id: 102,
                poisoned: false,
            }],
            None,
            None,
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        *sink.flushed.lock(),
        vec![101],
        "shutdown-locked pipeline must not consume new messages"
    );

    pipeline
        .drain_by(Instant::now() + Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(*sink.flushed.lock(), vec![101]);
}

#[tokio::test]
async fn shutdown_during_group_create_skips_autoclaim_and_in_flight_read_releases_without_processing()
 {
    use async_trait::async_trait;
    use kxed_plugins::batch_ingest::redis_protocol::{
        RedisAutoClaimReply, RedisStreamEntry, RedisStreamTransport,
    };
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;
    use tokio_util::sync::CancellationToken;

    struct GateTransport {
        group_blocked: Notify,
        group_allow: Notify,
        autoclaim_calls: AtomicUsize,
        xack_calls: AtomicUsize,
        released_ids: parking_lot::Mutex<Vec<String>>,
        return_entry_on_cancel: bool,
    }

    #[async_trait]
    impl RedisStreamTransport for GateTransport {
        async fn xadd_capped(
            &self,
            _k: &str,
            _n: usize,
            _f: Vec<(String, String)>,
        ) -> Result<String, String> {
            Ok("1-0".to_owned())
        }

        async fn xgroup_create_mkstream(&self, _k: &str, _g: &str) -> Result<(), String> {
            if !self.return_entry_on_cancel {
                self.group_blocked.notify_one();
                self.group_allow.notified().await;
            }
            Ok(())
        }

        async fn xreadgroup(
            &self,
            _k: &str,
            _g: &str,
            _c: &str,
            _n: usize,
            _b: Option<Duration>,
        ) -> Result<Vec<RedisStreamEntry>, String> {
            Ok(Vec::new())
        }

        async fn xreadgroup_cancellable(
            &self,
            _k: &str,
            _g: &str,
            _c: &str,
            _n: usize,
            _b: Option<Duration>,
            cancel: CancellationToken,
        ) -> Result<Vec<RedisStreamEntry>, String> {
            if !self.return_entry_on_cancel {
                return Ok(Vec::new());
            }
            self.group_blocked.notify_one();
            cancel.cancelled().await;
            let mut fields = BTreeMap::new();
            fields.insert("v".to_owned(), "1".to_owned());
            fields.insert("bytes".to_owned(), "32".to_owned());
            fields.insert(
                "payload".to_owned(),
                serde_json::to_string(&OrderEvent {
                    id: 909,
                    poisoned: false,
                })
                .unwrap(),
            );
            Ok(vec![RedisStreamEntry {
                id: "909-0".to_owned(),
                fields,
            }])
        }

        async fn xautoclaim(
            &self,
            _k: &str,
            _g: &str,
            _c: &str,
            _d: Duration,
            _s: &str,
            _n: usize,
        ) -> Result<RedisAutoClaimReply, String> {
            self.autoclaim_calls.fetch_add(1, Ordering::SeqCst);
            Ok(RedisAutoClaimReply {
                next_cursor: "0-0".to_owned(),
                entries: Vec::new(),
                deleted_ids: Vec::new(),
            })
        }

        async fn release_pending(
            &self,
            _k: &str,
            _g: &str,
            _c: &str,
            ids: &[String],
            _min_idle: Duration,
        ) -> Result<(), String> {
            self.released_ids.lock().extend(ids.iter().cloned());
            Ok(())
        }

        async fn xack(&self, _k: &str, _g: &str, _i: &[String]) -> Result<u64, String> {
            self.xack_calls.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }

        async fn xlen(&self, _k: &str) -> Result<usize, String> {
            Ok(1)
        }
    }

    // 1. 建组挂起期间进入停机：放行后不再发起 XAUTOCLAIM。
    let drain = kxed_core::plugin::BackgroundDrain::new();
    let state = AppState::default();
    state.insert("test", drain.clone()).unwrap();
    let transport = Arc::new(GateTransport {
        group_blocked: Notify::new(),
        group_allow: Notify::new(),
        autoclaim_calls: AtomicUsize::new(0),
        xack_calls: AtomicUsize::new(0),
        released_ids: parking_lot::Mutex::new(Vec::new()),
        return_entry_on_cancel: false,
    });
    let sink = OrderSink::default();
    let spec = BatchPipelineSpec::new("orders", sink.clone()).with_json_codec();
    let pipeline = RedisStreamPipeline::spawn_with_transport(
        fast_redis_config(),
        transport.clone(),
        Some("retiring-group".to_owned()),
        &spec,
        AppCtx::new(state),
    )
    .unwrap();
    tokio::time::timeout(EVENT_LIMIT, transport.group_blocked.notified())
        .await
        .unwrap();
    drain.enter_shutdown();
    transport.group_allow.notify_one();
    pipeline
        .drain_by(Instant::now() + Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(transport.autoclaim_calls.load(Ordering::SeqCst), 0);
    assert!(sink.flushed.lock().is_empty());

    // 2. 挂起的 XREADGROUP 在停领竞态瞬间拿到条目：不处理、不 ACK，并调用 release_pending 交接。
    let drain2 = kxed_core::plugin::BackgroundDrain::new();
    let state2 = AppState::default();
    state2.insert("test", drain2.clone()).unwrap();
    let transport2 = Arc::new(GateTransport {
        group_blocked: Notify::new(),
        group_allow: Notify::new(),
        autoclaim_calls: AtomicUsize::new(0),
        xack_calls: AtomicUsize::new(0),
        released_ids: parking_lot::Mutex::new(Vec::new()),
        return_entry_on_cancel: true,
    });
    let sink2 = OrderSink::default();
    let spec2 = BatchPipelineSpec::new("orders", sink2.clone()).with_json_codec();
    let pipeline2 = RedisStreamPipeline::spawn_with_transport(
        fast_redis_config(),
        transport2.clone(),
        Some("retiring-read".to_owned()),
        &spec2,
        AppCtx::new(state2),
    )
    .unwrap();
    tokio::time::timeout(EVENT_LIMIT, transport2.group_blocked.notified())
        .await
        .unwrap();
    drain2.enter_shutdown();
    pipeline2
        .drain_by(Instant::now() + Duration::from_secs(2))
        .await
        .unwrap();
    assert!(sink2.flushed.lock().is_empty());
    assert_eq!(transport2.xack_calls.load(Ordering::SeqCst), 0);
    assert_eq!(*transport2.released_ids.lock(), vec!["909-0".to_owned()]);
}
