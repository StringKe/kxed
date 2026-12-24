use super::MockTransport;
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::{DomainEventEnvelope, NewOutboxRecord};
use futures_util::future::BoxFuture;
use kxed_core::plugin::{BackgroundDrain, PluginStopSignal};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

const POLL_STEP: Duration = Duration::from_millis(10);
const DRAIN_LIMIT: Duration = Duration::from_secs(2);
const QUIET_PAUSE: Duration = Duration::from_millis(150);

fn make_record(index: usize, partition_key: &str, now_ms: i64) -> NewOutboxRecord {
    let event_id = format!("evt-drain-{index}");
    NewOutboxRecord {
        event_id: event_id.clone(),
        source_service: "orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: event_id,
        partition_key: partition_key.to_owned(),
        entity_key: Some(partition_key.to_owned()),
        payload_json: format!(r#"{{"index":{index}}}"#),
        occurred_at_ms: now_ms,
        source_updated_at_ms: now_ms,
        max_attempts: 4,
        created_at_ms: now_ms,
        request_id: None,
        traceparent: None,
    }
}

struct FailingCountingTransport {
    attempts: AtomicUsize,
}

impl FailingCountingTransport {
    fn new() -> Self {
        Self {
            attempts: AtomicUsize::new(0),
        }
    }

    fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }
}

impl DomainEventTransport for FailingCountingTransport {
    fn deliver<'a>(
        &'a self,
        _envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            Err(DomainEventError::Transport(
                "downstream unavailable".to_owned(),
            ))
        })
    }
}

#[tokio::test]
async fn relay_drains_backlog_across_multiple_batches_without_waiting_poll_interval() {
    let store = Arc::new(MemoryDomainEventStore::new());
    let now_ms = kxed_utils::time::now_unix_ms_i64() - 1_000;
    for i in 0..9 {
        store
            .insert_outbox(make_record(i, &format!("part-{i}"), now_ms))
            .await
            .unwrap();
    }

    let transport = Arc::new(MockTransport::new(0));
    let config = Arc::new(DomainEventsConfig {
        batch_size: 4,
        poll_interval: Duration::from_secs(30),
        ..Default::default()
    });
    let relay = Arc::new(OutboxRelay::new(
        store,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        config,
        "orders-drain".to_owned(),
        Arc::new(Notify::new()),
    ));

    let (signal, stop) = PluginStopSignal::new();
    let handle = tokio::spawn(Arc::clone(&relay).run_with_drain(stop, BackgroundDrain::new()));

    tokio::time::timeout(DRAIN_LIMIT, async {
        while transport.delivered().len() < 9 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("full batches must continue immediately without waiting 30s poll_interval");

    assert_eq!(transport.delivered().len(), 9);
    signal.cancel();
    tokio::time::timeout(DRAIN_LIMIT, handle)
        .await
        .expect("relay task must stop promptly")
        .unwrap();
}

#[tokio::test]
async fn relay_does_not_continue_immediately_when_full_batch_fails() {
    let store = Arc::new(MemoryDomainEventStore::new());
    let now_ms = kxed_utils::time::now_unix_ms_i64() - 1_000;
    for i in 0..8 {
        store
            .insert_outbox(make_record(i, &format!("part-{i}"), now_ms))
            .await
            .unwrap();
    }

    let transport = Arc::new(FailingCountingTransport::new());
    let config = Arc::new(DomainEventsConfig {
        batch_size: 4,
        poll_interval: Duration::from_secs(30),
        base_backoff: Duration::from_millis(10),
        max_backoff: Duration::from_millis(20),
        ..Default::default()
    });
    let relay = Arc::new(OutboxRelay::new(
        store,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        config,
        "orders-fail".to_owned(),
        Arc::new(Notify::new()),
    ));

    let (signal, stop) = PluginStopSignal::new();
    let handle = tokio::spawn(Arc::clone(&relay).run_with_drain(stop, BackgroundDrain::new()));

    tokio::time::timeout(DRAIN_LIMIT, async {
        while transport.attempts() < 4 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("first batch must attempt all 4 records");

    tokio::time::sleep(QUIET_PAUSE).await;
    assert_eq!(
        transport.attempts(),
        4,
        "full batch with zero sent must wait poll_interval instead of continuing immediately"
    );

    signal.cancel();
    tokio::time::timeout(DRAIN_LIMIT, handle)
        .await
        .expect("relay task must stop promptly")
        .unwrap();
}

#[tokio::test]
async fn relay_respects_configured_concurrency_and_preserves_key_order() {
    use parking_lot::Mutex;

    struct ConcurrencyProbeTransport {
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
        delivered: Mutex<Vec<String>>,
    }

    impl DomainEventTransport for ConcurrencyProbeTransport {
        fn deliver<'a>(
            &'a self,
            envelope: &'a DomainEventEnvelope,
        ) -> BoxFuture<'a, Result<(), DomainEventError>> {
            Box::pin(async move {
                let current = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_in_flight.fetch_max(current, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(20)).await;
                self.delivered.lock().push(envelope.event_id.clone());
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            })
        }
    }

    let now_ms = kxed_utils::time::now_unix_ms_i64() - 1_000;
    let store = Arc::new(MemoryDomainEventStore::new());
    for (i, part) in [(0, "p1"), (1, "p1"), (2, "p2"), (3, "p3")] {
        store
            .insert_outbox(make_record(i, part, now_ms))
            .await
            .unwrap();
    }

    let serial_transport = Arc::new(ConcurrencyProbeTransport {
        in_flight: AtomicUsize::new(0),
        max_in_flight: AtomicUsize::new(0),
        delivered: Mutex::new(Vec::new()),
    });
    let serial_relay = OutboxRelay::new(
        store,
        Arc::clone(&serial_transport) as Arc<dyn DomainEventTransport>,
        Arc::new(DomainEventsConfig {
            relay_concurrency: 1,
            ..Default::default()
        }),
        "orders-serial".to_owned(),
        Arc::new(Notify::new()),
    );
    let report = serial_relay.drain_once_at(now_ms + 100).await.unwrap();
    assert_eq!(report.sent, 4);
    assert_eq!(serial_transport.max_in_flight.load(Ordering::SeqCst), 1);
    let serial_order = serial_transport.delivered.lock().clone();
    let idx0 = serial_order
        .iter()
        .position(|id| id == "evt-drain-0")
        .unwrap();
    let idx1 = serial_order
        .iter()
        .position(|id| id == "evt-drain-1")
        .unwrap();
    assert!(idx0 < idx1, "same ordering key must preserve order");

    let store2 = Arc::new(MemoryDomainEventStore::new());
    for (i, part) in [(0, "p1"), (1, "p1"), (2, "p2"), (3, "p3")] {
        store2
            .insert_outbox(make_record(i, part, now_ms))
            .await
            .unwrap();
    }
    let concurrent_transport = Arc::new(ConcurrencyProbeTransport {
        in_flight: AtomicUsize::new(0),
        max_in_flight: AtomicUsize::new(0),
        delivered: Mutex::new(Vec::new()),
    });
    let concurrent_relay = OutboxRelay::new(
        store2,
        Arc::clone(&concurrent_transport) as Arc<dyn DomainEventTransport>,
        Arc::new(DomainEventsConfig {
            relay_concurrency: 2,
            ..Default::default()
        }),
        "orders-concurrent".to_owned(),
        Arc::new(Notify::new()),
    );
    let report2 = concurrent_relay.drain_once_at(now_ms + 100).await.unwrap();
    assert_eq!(report2.sent, 4);
    assert_eq!(concurrent_transport.max_in_flight.load(Ordering::SeqCst), 2);
    let concurrent_order = concurrent_transport.delivered.lock().clone();
    let c0 = concurrent_order
        .iter()
        .position(|id| id == "evt-drain-0")
        .unwrap();
    let c1 = concurrent_order
        .iter()
        .position(|id| id == "evt-drain-1")
        .unwrap();
    assert!(
        c0 < c1,
        "same ordering key must preserve order under concurrency"
    );
}
