#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
use super::sqlite_db;
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
use crate::domain_events::store::{SqlDomainEventStore, insert_outbox_batch_in_tx_with_table};
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::{DomainEventEnvelope, NewOutboxRecord, OutboxStatus};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
use sea_orm::TransactionTrait;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

pub(super) const WAIT_LIMIT: Duration = Duration::from_secs(5);
pub(super) const BASE_MS: i64 = 1_700_000_000_000;
pub(super) const LEASE_MS: i64 = 30_000;

pub(super) fn make_record(
    event_id: &str,
    partition_key: &str,
    max_attempts: u32,
) -> NewOutboxRecord {
    NewOutboxRecord {
        event_id: event_id.to_owned(),
        source_service: "shop".to_owned(),
        event_name: "order.changed".to_owned(),
        schema_version: 1,
        idempotency_key: event_id.to_owned(),
        partition_key: partition_key.to_owned(),
        entity_key: None,
        payload_json: "{}".to_owned(),
        occurred_at_ms: BASE_MS,
        source_updated_at_ms: BASE_MS,
        max_attempts,
        created_at_ms: BASE_MS,
        request_id: None,
        traceparent: None,
    }
}

struct GateTransport {
    entered: Notify,
    allow: Notify,
    seen: Mutex<Vec<String>>,
    gated: AtomicBool,
    gate_event_id: String,
}

impl GateTransport {
    fn new(gate_event_id: &str) -> Self {
        Self {
            entered: Notify::new(),
            allow: Notify::new(),
            seen: Mutex::new(Vec::new()),
            gated: AtomicBool::new(false),
            gate_event_id: gate_event_id.to_owned(),
        }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().clone()
    }
}

impl DomainEventTransport for GateTransport {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            if envelope.event_id == self.gate_event_id && !self.gated.swap(true, Ordering::SeqCst) {
                self.entered.notify_one();
                self.allow.notified().await;
            }
            self.seen.lock().push(envelope.event_id.clone());
            Ok(())
        })
    }
}

struct FailFirstEventTransport {
    fail_event_id: String,
    remaining_failures: AtomicUsize,
    seen: Mutex<Vec<String>>,
}

impl FailFirstEventTransport {
    fn new(fail_event_id: &str, failures: usize) -> Self {
        Self {
            fail_event_id: fail_event_id.to_owned(),
            remaining_failures: AtomicUsize::new(failures),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().clone()
    }
}

impl DomainEventTransport for FailFirstEventTransport {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            if envelope.event_id == self.fail_event_id
                && self
                    .remaining_failures
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                        if v > 0 { Some(v - 1) } else { None }
                    })
                    .is_ok()
            {
                return Err(DomainEventError::Transport("transient failure".to_owned()));
            }
            self.seen.lock().push(envelope.event_id.clone());
            Ok(())
        })
    }
}

async fn assert_leased_head_blocks_same_key_only(
    store_a: Arc<dyn DomainEventStore>,
    store_b: Arc<dyn DomainEventStore>,
) {
    let transport = Arc::new(GateTransport::new("one"));
    let cfg_a = Arc::new(DomainEventsConfig {
        batch_size: 1,
        lease_duration: Duration::from_millis(LEASE_MS as u64),
        ..Default::default()
    });
    let cfg_b = Arc::new(DomainEventsConfig {
        batch_size: 4,
        lease_duration: Duration::from_millis(LEASE_MS as u64),
        ..Default::default()
    });
    let relay_a = OutboxRelay::new(
        store_a,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        cfg_a,
        "relay-a".to_owned(),
        Arc::new(Notify::new()),
    );
    let relay_b = OutboxRelay::new(
        store_b,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        cfg_b,
        "relay-b".to_owned(),
        Arc::new(Notify::new()),
    );

    let task_a = tokio::spawn(async move { relay_a.drain_once_at(BASE_MS).await.unwrap() });
    tokio::time::timeout(WAIT_LIMIT, transport.entered.notified())
        .await
        .expect("relay A must enter deliver for event one");

    // A 仍持有 order-7 首条租约期间：B 应放行其他键 order-8，但 order-7 的 two 不能越过 one。
    let mid = relay_b.drain_once_at(BASE_MS + 1).await.unwrap();
    assert_eq!(
        mid.sent, 1,
        "only other-key event should be sent while one is leased"
    );
    assert_eq!(
        transport.seen(),
        vec!["other-1".to_owned()],
        "same-key event two must not bypass leased event one"
    );

    transport.allow.notify_one();
    let end_a = tokio::time::timeout(WAIT_LIMIT, task_a)
        .await
        .expect("relay A must finish")
        .unwrap();
    assert_eq!(end_a.sent, 1);

    let after = relay_b.drain_once_at(BASE_MS + 2).await.unwrap();
    assert_eq!(after.sent, 1);
    assert_eq!(
        transport.seen(),
        vec!["other-1".to_owned(), "one".to_owned(), "two".to_owned()]
    );
}

async fn assert_retry_backoff_blocks_same_key_only(store: Arc<dyn DomainEventStore>) {
    let transport = Arc::new(FailFirstEventTransport::new("one", 1));
    let cfg = Arc::new(DomainEventsConfig {
        batch_size: 4,
        base_backoff: Duration::from_millis(100),
        max_backoff: Duration::from_secs(1),
        lease_duration: Duration::from_millis(LEASE_MS as u64),
        ..Default::default()
    });
    let relay = OutboxRelay::new(
        store,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        cfg,
        "relay-retry".to_owned(),
        Arc::new(Notify::new()),
    );

    // 第 1 轮：one 失败退避，同批里的 two 必须停止投递并交还租约，other-1 正常投递。
    let r1 = relay.drain_once_at(BASE_MS).await.unwrap();
    assert_eq!(r1.retried, 1);
    assert_eq!(r1.sent, 1);
    assert_eq!(transport.seen(), vec!["other-1".to_owned()]);

    // 退避未到期前：two 仍不能越过 one。
    let r2 = relay.drain_once_at(BASE_MS + 50).await.unwrap();
    assert_eq!(r2.claimed, 0);
    assert_eq!(r2.sent, 0);
    assert_eq!(transport.seen(), vec!["other-1".to_owned()]);

    // 退避到期后：one 成功，同轮或后续按序送出 two。
    let r3 = relay.drain_once_at(BASE_MS + 100).await.unwrap();
    assert_eq!(r3.sent, 2);
    assert_eq!(
        transport.seen(),
        vec!["other-1".to_owned(), "one".to_owned(), "two".to_owned()]
    );
}

async fn assert_dead_letter_releases_same_key_tail(store: Arc<dyn DomainEventStore>) {
    let transport = Arc::new(FailFirstEventTransport::new("one", 1));
    let cfg = Arc::new(DomainEventsConfig {
        batch_size: 4,
        lease_duration: Duration::from_millis(LEASE_MS as u64),
        ..Default::default()
    });
    let relay = OutboxRelay::new(
        Arc::clone(&store),
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        cfg,
        "relay-dlq".to_owned(),
        Arc::new(Notify::new()),
    );

    let r1 = relay.drain_once_at(BASE_MS).await.unwrap();
    assert_eq!(r1.dead_lettered, 1);
    assert_eq!(r1.sent, 1);
    assert_eq!(transport.seen(), vec!["two".to_owned()]);

    let dlq = store.list_dead_letters(10).await.unwrap();
    assert_eq!(dlq.len(), 1);
    assert_eq!(dlq[0].event_id, "one");
    assert_eq!(dlq[0].status, OutboxStatus::DeadLetter);

    // 重投死信后 one 会晚于 two 送达。
    assert!(store.retry_dead_letter("one", BASE_MS + 10).await.unwrap());
    let r2 = relay.drain_once_at(BASE_MS + 10).await.unwrap();
    assert_eq!(r2.sent, 1);
    assert_eq!(transport.seen(), vec!["two".to_owned(), "one".to_owned()]);
}

#[tokio::test]
async fn memory_same_key_leased_head_blocks_only_same_key() {
    let store = Arc::new(MemoryDomainEventStore::new());
    store
        .insert_outbox(make_record("one", "order-7", 5))
        .await
        .unwrap();
    store
        .insert_outbox(make_record("two", "order-7", 5))
        .await
        .unwrap();
    store
        .insert_outbox(make_record("other-1", "order-8", 5))
        .await
        .unwrap();
    assert_leased_head_blocks_same_key_only(store.clone(), store).await;
}

#[tokio::test]
async fn memory_same_key_retry_backoff_blocks_only_same_key() {
    let store = Arc::new(MemoryDomainEventStore::new());
    store
        .insert_outbox(make_record("one", "order-7", 5))
        .await
        .unwrap();
    store
        .insert_outbox(make_record("two", "order-7", 5))
        .await
        .unwrap();
    store
        .insert_outbox(make_record("other-1", "order-8", 5))
        .await
        .unwrap();
    assert_retry_backoff_blocks_same_key_only(store).await;
}

#[tokio::test]
async fn memory_dead_letter_releases_same_key_tail() {
    let store = Arc::new(MemoryDomainEventStore::new());
    store
        .insert_outbox(make_record("one", "order-7", 1))
        .await
        .unwrap();
    store
        .insert_outbox(make_record("two", "order-7", 5))
        .await
        .unwrap();
    assert_dead_letter_releases_same_key_tail(store).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_same_key_leased_head_blocks_only_same_key() {
    let db = sqlite_db().await;
    let store_a = Arc::new(SqlDomainEventStore::new(db.clone()));
    let store_b = Arc::new(SqlDomainEventStore::new(db.clone()));
    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx_with_table(
        &tx,
        &store_a.tables().outbox,
        &[
            make_record("one", "order-7", 5),
            make_record("two", "order-7", 5),
            make_record("other-1", "order-8", 5),
        ],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_leased_head_blocks_same_key_only(store_a, store_b).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_same_key_retry_backoff_blocks_only_same_key() {
    let db = sqlite_db().await;
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));
    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx_with_table(
        &tx,
        &store.tables().outbox,
        &[
            make_record("one", "order-7", 5),
            make_record("two", "order-7", 5),
            make_record("other-1", "order-8", 5),
        ],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_retry_backoff_blocks_same_key_only(store).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_dead_letter_releases_same_key_tail() {
    let db = sqlite_db().await;
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));
    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx_with_table(
        &tx,
        &store.tables().outbox,
        &[
            make_record("one", "order-7", 1),
            make_record("two", "order-7", 5),
        ],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_dead_letter_releases_same_key_tail(store).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_empty_partition_key_falls_back_to_entity_key_then_event_id() {
    let db = sqlite_db().await;
    let store_a = Arc::new(SqlDomainEventStore::new(db.clone()));
    let store_b = Arc::new(SqlDomainEventStore::new(db.clone()));

    let mut ent_1 = make_record("ent-1", "", 5);
    ent_1.entity_key = Some("entity-A".to_owned());
    let mut ent_2 = make_record("ent-2", "   ", 5);
    ent_2.entity_key = Some("entity-A".to_owned());
    let no_key_1 = make_record("nokey-1", "", 5);
    let no_key_2 = make_record("nokey-2", "  ", 5);

    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx_with_table(
        &tx,
        &store_a.tables().outbox,
        &[ent_1, ent_2, no_key_1, no_key_2],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // A 领走 ent-1（落库已归一化为 entity-A），B 不能领取 ent-2，但两个无键事件（归一化为各自 event_id）互不阻塞。
    let claimed_a = store_a
        .claim_outbox("owner-a", BASE_MS, BASE_MS + LEASE_MS, 1)
        .await
        .unwrap();
    assert_eq!(claimed_a.len(), 1);
    assert_eq!(claimed_a[0].event_id, "ent-1");
    assert_eq!(claimed_a[0].partition_key, "entity-A");

    let claimed_b = store_b
        .claim_outbox("owner-b", BASE_MS + 1, BASE_MS + LEASE_MS, 10)
        .await
        .unwrap();
    let ids_b: Vec<&str> = claimed_b.iter().map(|r| r.event_id.as_str()).collect();
    assert_eq!(
        ids_b,
        vec!["nokey-1", "nokey-2"],
        "empty partition_key without entity_key must fall back to event_id and not block each other"
    );
    assert_eq!(claimed_b[0].partition_key, "nokey-1");
    assert_eq!(claimed_b[1].partition_key, "nokey-2");
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_missing_partition_index_fails_closed_until_migrated() {
    use crate::domain_events::store::domain_events_migrations;
    use sea_orm::ConnectionTrait;
    use sea_orm_migration::SchemaManager;

    let db = sqlite_db().await;
    db.execute_unprepared("DROP INDEX kxed_domain_outbox_partition")
        .await
        .unwrap();

    let store = SqlDomainEventStore::new(db.clone());
    let check_err = store.check_tables().await.unwrap_err().to_string();
    assert!(
        check_err.contains("kxed_domain_outbox_partition"),
        "check_tables must fail closed when partition index is missing: {check_err}"
    );
    let claim_err = store
        .claim_outbox("relay-1", BASE_MS, BASE_MS + LEASE_MS, 10)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        claim_err.contains("kxed_domain_outbox_partition"),
        "claim_outbox must fail closed when partition index is missing: {claim_err}"
    );

    // 迁移可幂等重复执行；补齐索引后恢复正常。
    let manager = SchemaManager::new(&db);
    let migrations = domain_events_migrations();
    migrations[2].up(&manager).await.unwrap();
    migrations[2].up(&manager).await.unwrap();

    store.check_tables().await.unwrap();
    assert!(
        store
            .claim_outbox("relay-1", BASE_MS, BASE_MS + LEASE_MS, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_same_tx_batch_ids_strictly_match_insertion_order() {
    let db = sqlite_db().await;
    let store = SqlDomainEventStore::new(db.clone());
    let batch: Vec<NewOutboxRecord> = (0..20)
        .map(|i| make_record(&format!("batch-{i:02}"), "order-batch", 5))
        .collect();
    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx_with_table(&tx, &store.tables().outbox, &batch)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let claimed = store
        .claim_outbox("owner-batch", BASE_MS, BASE_MS + LEASE_MS, 20)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 20);
    for pair in claimed.windows(2) {
        assert!(
            pair[0].id < pair[1].id,
            "batch Snowflake IDs must be strictly increasing"
        );
    }
    let ids: Vec<String> = claimed.into_iter().map(|r| r.event_id).collect();
    let expected: Vec<String> = (0..20).map(|i| format!("batch-{i:02}")).collect();
    assert_eq!(ids, expected);
}
