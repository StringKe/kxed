use super::{build_service, MockTransport, OrderCreated};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
use crate::domain_events::transport::BridgedTransport;
use crate::domain_events::types::{OutboxMeta, OutboxStatus};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

async fn assert_backoff_dlq_and_retry(store: Arc<dyn DomainEventStore>) {
    let transport = Arc::new(MockTransport::new(3));
    let cfg = DomainEventsConfig {
        max_attempts: 3,
        base_backoff: Duration::from_millis(100),
        max_backoff: Duration::from_secs(1),
        ..Default::default()
    };

    let svc = build_service(
        "gw-orders",
        Arc::clone(&store),
        Arc::clone(&transport) as Arc<dyn crate::domain_events::DomainEventTransport>,
        SubscriptionRegistry::new(),
        cfg,
    );

    let rec = svc
        .emit_with(
            &OrderCreated {
                order_id: "ord-dlq".to_owned(),
                amount_cents: 500,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some("evt-dlq-1".to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let t0 = rec.created_at_ms;
    // 第 1 次失败 -> 退避 100ms
    let r1 = svc.drain_once_at(t0).await.unwrap();
    assert_eq!(r1.claimed, 1);
    assert_eq!(r1.retried, 1);
    assert_eq!(r1.dead_lettered, 0);

    // 退避未到期前不认领
    let r_early = svc.drain_once_at(t0 + 50).await.unwrap();
    assert_eq!(r_early.claimed, 0);

    // 第 2 次失败 -> 退避 200ms
    let r2 = svc.drain_once_at(t0 + 100).await.unwrap();
    assert_eq!(r2.claimed, 1);
    assert_eq!(r2.retried, 1);

    // 200ms 未到期前不认领
    let r_early2 = svc.drain_once_at(t0 + 250).await.unwrap();
    assert_eq!(r_early2.claimed, 0);

    // 第 3 次失败 -> 达到 max_attempts 进入 dead_letter
    let r3 = svc.drain_once_at(t0 + 300).await.unwrap();
    assert_eq!(r3.claimed, 1);
    assert_eq!(r3.dead_lettered, 1);

    let dlq = svc.list_dead_letters(10).await.unwrap();
    assert_eq!(dlq.len(), 1);
    assert_eq!(dlq[0].event_id, "evt-dlq-1");
    assert_eq!(dlq[0].status, OutboxStatus::DeadLetter);

    // 手动重投后成功送达
    assert!(svc.retry_dead_letter("evt-dlq-1").await.unwrap());
    let after = kxed_utils::time::now_unix_ms_i64() + 1_000;
    let r4 = svc.drain_once_at(after).await.unwrap();
    assert_eq!(r4.claimed, 1);
    assert_eq!(r4.sent, 1);
    assert!(svc.list_dead_letters(10).await.unwrap().is_empty());
    assert_eq!(transport.delivered().len(), 1);
}

#[tokio::test]
async fn memory_store_exponential_backoff_dlq_and_manual_retry() {
    let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
    assert_backoff_dlq_and_retry(store).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_store_exponential_backoff_dlq_and_manual_retry() {
    use crate::domain_events::store::SqlDomainEventStore;
    let db = super::sqlite_db().await;
    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db));
    assert_backoff_dlq_and_retry(store).await;
}

#[tokio::test]
async fn retry_all_dead_letters_and_webhook_bridge_invoked() {
    let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
    let base = Arc::new(MockTransport::new(2));
    let bridged_ids = Arc::new(Mutex::new(Vec::<String>::new()));
    let bridged_clone = Arc::clone(&bridged_ids);
    let transport = Arc::new(BridgedTransport::new(
        Arc::clone(&base) as Arc<dyn crate::domain_events::DomainEventTransport>,
        vec![Arc::new(
            move |env: &crate::domain_events::DomainEventEnvelope| {
                let id = env.event_id.clone();
                let list = Arc::clone(&bridged_clone);
                async move {
                    list.lock().push(id);
                    Ok(())
                }
            },
        )],
    ));
    let cfg = DomainEventsConfig {
        max_attempts: 1,
        ..Default::default()
    };
    let svc = build_service(
        "gw-orders",
        Arc::clone(&store),
        transport,
        SubscriptionRegistry::new(),
        cfg,
    );

    let r1 = svc
        .emit_with(
            &OrderCreated {
                order_id: "o1".to_owned(),
                amount_cents: 10,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some("e1".to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    svc.emit_with(
        &OrderCreated {
            order_id: "o2".to_owned(),
            amount_cents: 20,
            revoked: false,
        },
        OutboxMeta {
            event_id: Some("e2".to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let tick1 = svc.drain_once_at(r1.created_at_ms + 100).await.unwrap();
    assert_eq!(tick1.dead_lettered, 2);
    assert!(bridged_ids.lock().is_empty());

    let reset = svc.retry_all_dead_letters().await.unwrap();
    assert_eq!(reset, 2);
    let tick2 = svc
        .drain_once_at(kxed_utils::time::now_unix_ms_i64() + 1_000)
        .await
        .unwrap();
    assert_eq!(tick2.sent, 2);
    assert_eq!(*bridged_ids.lock(), vec!["e1".to_owned(), "e2".to_owned()]);
}

#[tokio::test]
async fn outbox_captures_and_relays_request_id_and_traceparent() {
    use crate::domain_events::transport::DomainEventTransport;
    use crate::domain_events::types::DomainEventEnvelope;
    use futures_util::future::BoxFuture;

    struct RecordingTransport {
        envelopes: Mutex<Vec<DomainEventEnvelope>>,
        scopes: Mutex<Vec<Option<String>>>,
    }
    impl DomainEventTransport for RecordingTransport {
        fn deliver<'a>(
            &'a self,
            envelope: &'a DomainEventEnvelope,
        ) -> BoxFuture<'a, Result<(), crate::domain_events::DomainEventError>> {
            Box::pin(async move {
                self.scopes
                    .lock()
                    .push(kxed_core::audit::current_request_id());
                self.envelopes.lock().push(envelope.clone());
                Ok(())
            })
        }
    }

    let tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
    let transport = Arc::new(RecordingTransport {
        envelopes: Mutex::new(Vec::new()),
        scopes: Mutex::new(Vec::new()),
    });
    let svc = super::build_service(
        "orders",
        store,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );

    let req_ctx =
        kxed_core::RequestContext::new("req-de-trace-1", kxed_core::plugin::AppState::default());
    let saved = kxed_core::audit::within_request(req_ctx, async {
        svc.emit_with(
            &OrderCreated {
                order_id: "ord-trace".to_owned(),
                amount_cents: 99,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some("evt-trace-1".to_owned()),
                traceparent: Some(tp.to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap()
    })
    .await;

    assert_eq!(saved.request_id.as_deref(), Some("req-de-trace-1"));
    assert_eq!(saved.traceparent.as_deref(), Some(tp));

    let tick = svc.drain_once_at(saved.created_at_ms + 10).await.unwrap();
    assert_eq!(tick.sent, 1);
    let delivered = transport.envelopes.lock().clone();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].request_id.as_deref(), Some("req-de-trace-1"));
    assert_eq!(delivered[0].traceparent.as_deref(), Some(tp));
    assert_eq!(
        transport.scopes.lock().as_slice(),
        &[Some("req-de-trace-1".to_owned())]
    );
}
