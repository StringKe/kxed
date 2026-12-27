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
async fn shutdown_during_group_create_skips_autoclaim_and_late_read_leaves_pel_untouched() {
    use async_trait::async_trait;
    use kxed_plugins::batch_ingest::redis_protocol::{
        RedisAutoClaimReply, RedisStreamEntry, RedisStreamTransport,
    };
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;
    use tokio_util::sync::CancellationToken;

    struct GateTransport {
        inner: SimulatedRedisStream,
        group_blocked: Notify,
        group_allow: Notify,
        autoclaim_calls: AtomicUsize,
        delay_read_reply: bool,
    }

    #[async_trait]
    impl RedisStreamTransport for GateTransport {
        async fn xadd_capped(
            &self,
            k: &str,
            n: usize,
            f: Vec<(String, String)>,
        ) -> Result<String, String> {
            self.inner.xadd_capped(k, n, f).await
        }

        async fn xgroup_create_mkstream(&self, k: &str, g: &str) -> Result<(), String> {
            if !self.delay_read_reply {
                self.group_blocked.notify_one();
                self.group_allow.notified().await;
            }
            self.inner.xgroup_create_mkstream(k, g).await
        }

        async fn xreadgroup(
            &self,
            k: &str,
            g: &str,
            c: &str,
            n: usize,
            b: Option<Duration>,
        ) -> Result<Vec<RedisStreamEntry>, String> {
            self.inner.xreadgroup(k, g, c, n, b).await
        }

        async fn xreadgroup_cancellable(
            &self,
            k: &str,
            g: &str,
            c: &str,
            n: usize,
            b: Option<Duration>,
            _cancel: CancellationToken,
        ) -> Result<Vec<RedisStreamEntry>, String> {
            if !self.delay_read_reply {
                return Ok(Vec::new());
            }
            let items = self.inner.xreadgroup(k, g, c, n, b).await?;
            if !items.is_empty() {
                self.group_blocked.notify_one();
                self.group_allow.notified().await;
            }
            Ok(items)
        }

        async fn xautoclaim(
            &self,
            k: &str,
            g: &str,
            c: &str,
            d: Duration,
            s: &str,
            n: usize,
        ) -> Result<RedisAutoClaimReply, String> {
            self.autoclaim_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.xautoclaim(k, g, c, d, s, n).await
        }

        async fn xack(&self, k: &str, g: &str, i: &[String]) -> Result<u64, String> {
            self.inner.xack(k, g, i).await
        }

        async fn xlen(&self, k: &str) -> Result<usize, String> {
            self.inner.xlen(k).await
        }
    }

    // 1. 建组挂起期间进入停机：放行后不再发起 XAUTOCLAIM。
    let drain = kxed_core::plugin::BackgroundDrain::new();
    let state = AppState::default();
    state.insert("test", drain.clone()).unwrap();
    let transport = Arc::new(GateTransport {
        inner: SimulatedRedisStream::default(),
        group_blocked: Notify::new(),
        group_allow: Notify::new(),
        autoclaim_calls: AtomicUsize::new(0),
        delay_read_reply: false,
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

    // 2. 退役实例迟到的 XREADGROUP 回包：不处理、不 ACK、不改动 PEL 所有者与空闲时间。
    let shared = SimulatedRedisStream::default();
    let payload = serde_json::to_string(&OrderEvent {
        id: 909,
        poisoned: false,
    })
    .unwrap();
    let entry_id = shared.inject_raw(BTreeMap::from([
        ("v".to_owned(), "1".to_owned()),
        ("bytes".to_owned(), "32".to_owned()),
        ("payload".to_owned(), payload),
    ]));

    let drain2 = kxed_core::plugin::BackgroundDrain::new();
    let state2 = AppState::default();
    state2.insert("test", drain2.clone()).unwrap();
    let transport2 = Arc::new(GateTransport {
        inner: shared.clone(),
        group_blocked: Notify::new(),
        group_allow: Notify::new(),
        autoclaim_calls: AtomicUsize::new(0),
        delay_read_reply: true,
    });
    let sink2 = OrderSink::default();
    let spec2 = BatchPipelineSpec::new("orders", sink2.clone()).with_json_codec();
    let cfg = fast_redis_config();
    let pipeline2 = RedisStreamPipeline::spawn_with_transport(
        cfg.clone(),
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
    assert_eq!(
        shared.pending_owner(&entry_id).as_deref(),
        Some("retiring-read")
    );

    // 模拟空闲期到期后 live-peer 正常接管该条目，再放行退役实例的迟到回包。
    shared.age_pending_entries(Duration::from_secs(5));
    let claimed = shared
        .xautoclaim(
            "orders",
            &cfg.redis_consumer_group,
            "live-peer",
            cfg.redis_claim_idle_timeout,
            "0-0",
            10,
        )
        .await
        .unwrap();
    assert_eq!(claimed.entries.len(), 1);
    assert_eq!(
        shared.pending_owner(&entry_id).as_deref(),
        Some("live-peer")
    );

    transport2.group_allow.notify_one();
    pipeline2
        .drain_by(Instant::now() + Duration::from_secs(2))
        .await
        .unwrap();

    assert!(sink2.flushed.lock().is_empty());
    assert_eq!(shared.acked_count(), 0);
    assert_eq!(
        shared.pending_owner(&entry_id).as_deref(),
        Some("live-peer")
    );
    let stolen = shared
        .xautoclaim(
            "orders",
            &cfg.redis_consumer_group,
            "successor",
            cfg.redis_claim_idle_timeout,
            "0-0",
            10,
        )
        .await
        .unwrap();
    assert!(stolen.entries.is_empty());
}
