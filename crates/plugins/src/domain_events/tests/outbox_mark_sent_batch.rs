use super::{OrderCreated, build_service, sqlite_db};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::store::{
    DomainEventStore, SqlDomainEventStore, insert_outbox_batch_in_tx,
};
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::{DomainEventEnvelope, NewOutboxRecord, OutboxMeta};
use futures_util::future::BoxFuture;
use kxed_core::plugin::{BackgroundDrain, PluginStopSignal};
use parking_lot::Mutex;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Barrier, Notify};

const SHUTDOWN_WAIT_LIMIT: Duration = Duration::from_secs(2);
const BUFFER_SETTLE_PAUSE: Duration = Duration::from_millis(20);

fn make_record(event_id: &str, partition_key: &str, now_ms: i64) -> NewOutboxRecord {
    NewOutboxRecord {
        event_id: event_id.to_owned(),
        source_service: "orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: event_id.to_owned(),
        partition_key: partition_key.to_owned(),
        entity_key: None,
        payload_json: "{}".to_owned(),
        occurred_at_ms: now_ms,
        source_updated_at_ms: now_ms,
        max_attempts: 3,
        created_at_ms: now_ms,
        request_id: None,
        traceparent: None,
    }
}

async fn row_state(db: &DatabaseConnection, event_id: &str) -> (String, Option<String>, i32) {
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "SELECT status, lease_owner, attempts FROM kxed_domain_outbox \
                 WHERE event_id = '{event_id}'"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    (
        row.try_get_by_index(0).unwrap(),
        row.try_get_by_index(1).unwrap(),
        row.try_get_by_index(2).unwrap(),
    )
}

struct AlwaysOkTransport;

impl DomainEventTransport for AlwaysOkTransport {
    fn deliver<'a>(
        &'a self,
        _envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn batch_mark_sent_coalesces_64_distinct_keys_into_single_update() {
    let mut db = sqlite_db().await;
    let mark_sent_updates = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&mark_sent_updates);
    db.set_metric_callback(move |info| {
        if info.statement.sql.contains("SET status = 'sent'") {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    let now_ms = 1_700_000_000_000_i64;
    let records: Vec<NewOutboxRecord> = (0..64)
        .map(|i| make_record(&format!("evt-batch-{i}"), &format!("pk-{i}"), now_ms))
        .collect();
    insert_outbox_batch_in_tx(&db, &records).await.unwrap();

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let svc = build_service(
        "orders",
        store,
        Arc::new(AlwaysOkTransport),
        SubscriptionRegistry::new(),
        DomainEventsConfig {
            batch_size: 64,
            relay_concurrency: 8,
            ..Default::default()
        },
    );

    let report = svc.drain_once_at(now_ms + 100).await.unwrap();
    assert_eq!(report.claimed, 64);
    assert_eq!(report.sent, 64);
    assert_eq!(
        mark_sent_updates.load(Ordering::SeqCst),
        1,
        "64 条事件应合并为 1 条批量 UPDATE 语句"
    );

    let sent_count: i64 = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM kxed_domain_outbox WHERE status = 'sent'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(sent_count, 64);
}

#[tokio::test]
async fn batch_mark_sent_releases_trailing_same_key_events_on_middle_failure() {
    struct FailSecondTransport;
    impl DomainEventTransport for FailSecondTransport {
        fn deliver<'a>(
            &'a self,
            envelope: &'a DomainEventEnvelope,
        ) -> BoxFuture<'a, Result<(), DomainEventError>> {
            Box::pin(async move {
                if envelope.event_id == "seq-2" {
                    Err(DomainEventError::Transport("middle failure".to_owned()))
                } else {
                    Ok(())
                }
            })
        }
    }

    let db = sqlite_db().await;
    let now_ms = 1_700_000_000_000_i64;
    let records = [
        make_record("seq-1", "same-key", now_ms),
        make_record("seq-2", "same-key", now_ms),
        make_record("seq-3", "same-key", now_ms),
    ];
    insert_outbox_batch_in_tx(&db, &records).await.unwrap();

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let svc = build_service(
        "orders",
        store,
        Arc::new(FailSecondTransport),
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );

    let report = svc.drain_once_at(now_ms + 100).await.unwrap();
    assert_eq!(report.claimed, 3);
    assert_eq!(report.sent, 1);
    assert_eq!(report.retried, 1);

    let (s1, o1, _) = row_state(&db, "seq-1").await;
    let (s2, o2, a2) = row_state(&db, "seq-2").await;
    let (s3, o3, a3) = row_state(&db, "seq-3").await;
    assert_eq!((s1.as_str(), o1), ("sent", None));
    assert_eq!((s2.as_str(), o2, a2), ("pending", None, 1));
    assert_eq!(
        (s3.as_str(), o3, a3),
        ("pending", None, 0),
        "同键后续事件应退还租约且不被标记为已发送"
    );
}

#[tokio::test]
async fn batch_mark_sent_does_not_overwrite_row_taken_over_by_another_owner() {
    struct HijackFirstTransport {
        db: DatabaseConnection,
    }
    impl DomainEventTransport for HijackFirstTransport {
        fn deliver<'a>(
            &'a self,
            envelope: &'a DomainEventEnvelope,
        ) -> BoxFuture<'a, Result<(), DomainEventError>> {
            Box::pin(async move {
                if envelope.event_id == "evt-hijack-1" {
                    self.db
                        .execute_unprepared(
                            "UPDATE kxed_domain_outbox \
                             SET lease_owner = 'other-instance', lease_until_ms = 9999999999999 \
                             WHERE event_id = 'evt-hijack-1'",
                        )
                        .await
                        .unwrap();
                }
                Ok(())
            })
        }
    }

    let db = sqlite_db().await;
    let now_ms = 1_700_000_000_000_i64;
    let records = [
        make_record("evt-hijack-1", "pk-1", now_ms),
        make_record("evt-hijack-2", "pk-2", now_ms),
    ];
    insert_outbox_batch_in_tx(&db, &records).await.unwrap();

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let svc = build_service(
        "orders",
        store,
        Arc::new(HijackFirstTransport { db: db.clone() }),
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );

    let report = svc.drain_once_at(now_ms + 100).await.unwrap();
    assert_eq!(report.claimed, 2);
    assert_eq!(report.sent, 1);

    let (s1, o1, _) = row_state(&db, "evt-hijack-1").await;
    let (s2, o2, _) = row_state(&db, "evt-hijack-2").await;
    assert_eq!(
        (s1.as_str(), o1.as_deref()),
        ("pending", Some("other-instance")),
        "租约被他人接手的行不得被批量标记覆盖"
    );
    assert_eq!((s2.as_str(), o2), ("sent", None));
}

#[tokio::test]
async fn shutdown_flushes_delivered_pending_ids_before_surrendering_leases() {
    struct BlockingSecondTransport {
        first_done: Arc<Notify>,
        second_started: Arc<Barrier>,
        delivered: Mutex<Vec<String>>,
    }
    impl DomainEventTransport for BlockingSecondTransport {
        fn deliver<'a>(
            &'a self,
            envelope: &'a DomainEventEnvelope,
        ) -> BoxFuture<'a, Result<(), DomainEventError>> {
            Box::pin(async move {
                if envelope.event_id == "evt-stop-1" {
                    self.delivered.lock().push(envelope.event_id.clone());
                    self.first_done.notify_one();
                    Ok(())
                } else {
                    self.second_started.wait().await;
                    std::future::pending::<()>().await;
                    Ok(())
                }
            })
        }
    }

    let db = sqlite_db().await;
    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let now_ms = kxed_utils::time::now_unix_ms_i64() - 1_000;
    insert_outbox_batch_in_tx(
        &db,
        &[
            make_record("evt-stop-1", "pk-stop-1", now_ms),
            make_record("evt-stop-2", "pk-stop-2", now_ms),
        ],
    )
    .await
    .unwrap();

    let first_done = Arc::new(Notify::new());
    let second_started = Arc::new(Barrier::new(2));
    let transport = Arc::new(BlockingSecondTransport {
        first_done: Arc::clone(&first_done),
        second_started: Arc::clone(&second_started),
        delivered: Mutex::new(Vec::new()),
    });
    let relay = Arc::new(OutboxRelay::new(
        store,
        transport,
        Arc::new(DomainEventsConfig {
            batch_size: 64,
            relay_concurrency: 2,
            poll_interval: Duration::from_secs(30),
            ..Default::default()
        }),
        "orders-shutdown".to_owned(),
        Arc::new(Notify::new()),
    ));

    let (signal, stop) = PluginStopSignal::new();
    let handle = tokio::spawn(Arc::clone(&relay).run_with_drain(stop, BackgroundDrain::new()));

    // 等第 1 条投递成功进入缓冲、且第 2 条正在投递中时触发停机
    tokio::time::timeout(SHUTDOWN_WAIT_LIMIT, async {
        first_done.notified().await;
        second_started.wait().await;
    })
    .await
    .expect("both events should enter delivery");
    // 让出调度确保第 1 条的 record_delivered 完成写入共享缓冲
    tokio::time::sleep(BUFFER_SETTLE_PAUSE).await;

    signal.cancel();
    tokio::time::timeout(SHUTDOWN_WAIT_LIMIT, handle)
        .await
        .expect("relay should stop promptly")
        .unwrap();

    let (s1, o1, _) = row_state(&db, "evt-stop-1").await;
    let (s2, o2, a2) = row_state(&db, "evt-stop-2").await;
    assert_eq!(
        (s1.as_str(), o1),
        ("sent", None),
        "停机时已投递未冲刷的事件须先落库为 sent"
    );
    assert_eq!(
        (s2.as_str(), o2, a2),
        ("pending", None, 0),
        "未投递完成的事件须由 surrender_leases 交还租约"
    );
}

#[tokio::test]
async fn default_trait_mark_sent_batch_keeps_memory_store_compatible() {
    let store = Arc::new(crate::domain_events::MemoryDomainEventStore::new());
    let svc = build_service(
        "orders",
        Arc::clone(&store) as Arc<dyn DomainEventStore>,
        Arc::new(AlwaysOkTransport),
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );
    let mut ts = 0;
    for i in 0..10 {
        let rec = svc
            .emit_with(
                &OrderCreated {
                    order_id: format!("ord-{i}"),
                    amount_cents: i,
                    revoked: false,
                },
                OutboxMeta {
                    event_id: Some(format!("mem-evt-{i}")),
                    partition_key: Some(format!("mem-pk-{i}")),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        ts = rec.created_at_ms;
    }
    let report = svc.drain_once_at(ts + 100).await.unwrap();
    assert_eq!(report.sent, 10);
}
