use super::{MockTransport, OrderCreated, build_service, sqlite_db};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::store::{DomainEventStore, SqlDomainEventStore};
use crate::domain_events::types::OutboxMeta;
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::sync::Arc;

#[tokio::test]
async fn tx_commit_makes_event_visible_and_rollback_discards_event() {
    let db = sqlite_db().await;
    db.execute_unprepared("CREATE TABLE orders_demo (id TEXT PRIMARY KEY)")
        .await
        .unwrap();
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));
    let transport = Arc::new(MockTransport::new(0));
    let svc = build_service(
        "gw-orders",
        Arc::clone(&store) as Arc<dyn DomainEventStore>,
        transport,
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );

    // 事务回滚：业务表与 Outbox 一起消失。
    let tx_rb = db.begin().await.unwrap();
    tx_rb
        .execute_unprepared("INSERT INTO orders_demo (id) VALUES ('ord-rb')")
        .await
        .unwrap();
    svc.emit_in_tx_with(
        &tx_rb,
        &OrderCreated {
            order_id: "ord-rb".to_owned(),
            amount_cents: 100,
            revoked: false,
        },
        OutboxMeta {
            event_id: Some("evt-rb".to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tx_rb.rollback().await.unwrap();

    // 事务提交：业务表与 Outbox 一起可见。
    let tx_ok = db.begin().await.unwrap();
    tx_ok
        .execute_unprepared("INSERT INTO orders_demo (id) VALUES ('ord-ok')")
        .await
        .unwrap();
    svc.emit_in_tx_with(
        &tx_ok,
        &OrderCreated {
            order_id: "ord-ok".to_owned(),
            amount_cents: 250,
            revoked: false,
        },
        OutboxMeta {
            event_id: Some("evt-ok".to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tx_ok.commit().await.unwrap();

    let now = kxed_utils::time::now_unix_ms_i64() + 10_000;
    let claimed = store
        .claim_outbox("relay-a", now, now + 30_000, 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].event_id, "evt-ok");
    assert_eq!(claimed[0].event_name, "orders.created");
    assert_eq!(claimed[0].source_service, "gw-orders");
}

#[tokio::test]
async fn multi_instance_lease_is_exclusive_and_recovers_after_expiry_or_surrender() {
    let db = sqlite_db().await;
    let store = Arc::new(SqlDomainEventStore::new(db));
    let svc = build_service(
        "gw-orders",
        Arc::clone(&store) as Arc<dyn DomainEventStore>,
        Arc::new(MockTransport::new(0)),
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );

    for idx in 1..=3 {
        svc.emit_with(
            &OrderCreated {
                order_id: format!("ord-{idx}"),
                amount_cents: idx * 100,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some(format!("evt-{idx}")),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    let t0 = kxed_utils::time::now_unix_ms_i64() + 10_000;
    let a = store
        .claim_outbox("inst-a:1", t0, t0 + 5_000, 2)
        .await
        .unwrap();
    let b = store
        .claim_outbox("inst-b:1", t0, t0 + 5_000, 2)
        .await
        .unwrap();
    let c = store
        .claim_outbox("inst-c:1", t0, t0 + 5_000, 2)
        .await
        .unwrap();

    assert_eq!(a.len(), 2);
    assert_eq!(b.len(), 1);
    assert!(c.is_empty());
    let ids_a: Vec<&str> = a.iter().map(|r| r.event_id.as_str()).collect();
    let ids_b: Vec<&str> = b.iter().map(|r| r.event_id.as_str()).collect();
    assert!(ids_a.iter().all(|id| !ids_b.contains(id)));

    // 优雅停机交还 inst-b 的租约后，inst-c 在租约未过期时即可立即接手且 attempts 退还。
    let surrendered = store.surrender_leases("inst-b:1", t0 + 100).await.unwrap();
    assert_eq!(surrendered, 1);
    let reclaimed_b = store
        .claim_outbox("inst-c:2", t0 + 100, t0 + 5_000, 5)
        .await
        .unwrap();
    assert_eq!(reclaimed_b.len(), 1);
    assert_eq!(reclaimed_b[0].event_id, b[0].event_id);
    assert_eq!(reclaimed_b[0].attempts, 1);

    // 租约超时后，inst-d 自动回收 inst-a 与 inst-c 持有的未完成行。
    let expired = store
        .claim_outbox("inst-d:1", t0 + 6_000, t0 + 12_000, 10)
        .await
        .unwrap();
    assert_eq!(expired.len(), 3);
}

#[tokio::test]
async fn single_clean_migration_includes_trace_columns_and_round_trips() {
    use crate::domain_events::store::domain_events_migrations;
    use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
    use sea_orm::{ConnectOptions, Database};

    struct CleanMigrator;
    impl MigratorTrait for CleanMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            domain_events_migrations()
        }
    }

    assert_eq!(domain_events_migrations().len(), 4);

    let mut opts = ConnectOptions::new("sqlite::memory:");
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();

    CleanMigrator::up(&db, None).await.unwrap();
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));
    store.check_tables().await.unwrap();

    let svc = build_service(
        "gw-orders",
        Arc::clone(&store) as Arc<dyn DomainEventStore>,
        Arc::new(MockTransport::new(0)),
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );
    let traceparent = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";
    svc.emit_with(
        &OrderCreated {
            order_id: "ord-trace-1".to_owned(),
            amount_cents: 500,
            revoked: false,
        },
        OutboxMeta {
            event_id: Some("evt-trace-1".to_owned()),
            request_id: Some("req-clean-01".to_owned()),
            traceparent: Some(traceparent.to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let now = kxed_utils::time::now_unix_ms_i64() + 10_000;
    let claimed = store
        .claim_outbox("relay-clean", now, now + 30_000, 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].event_id, "evt-trace-1");
    assert_eq!(claimed[0].request_id.as_deref(), Some("req-clean-01"));
    assert_eq!(claimed[0].traceparent.as_deref(), Some(traceparent));
}

#[tokio::test]
async fn custom_table_prefix_and_override_tables_round_trip_end_to_end() {
    use crate::domain_events::store::InboxCommit;
    use crate::domain_events::types::{InboxOutcome, VersionedKey};
    use crate::domain_events::{DomainEventTables, DomainEvents, DomainEventsPlugin};
    use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
    use crate::seaorm::{MigrationLock, SeaOrmPlugin};
    use kxed_core::testing::PluginHarness;
    use sea_orm::DatabaseConnection;

    struct EmptyAppMigrator;
    impl MigratorTrait for EmptyAppMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            Vec::new()
        }
    }

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<EmptyAppMigrator>(MigrationLock::new("domain_events_test")),
        )
        .plugin(
            DomainEventsPlugin::new("gw-orders")
                .with_config(DomainEventsConfig {
                    enabled: false,
                    ..Default::default()
                })
                .with_table_prefix("acme"),
        )
        .boot()
        .await
        .unwrap();

    let db = running.require_state::<DatabaseConnection>().unwrap();
    let svc = running.require_state::<DomainEvents>().unwrap();

    let tx = db.begin().await.unwrap();
    svc.emit_in_tx_with(
        &tx,
        &OrderCreated {
            order_id: "ord-pref-1".to_owned(),
            amount_cents: 999,
            revoked: false,
        },
        OutboxMeta {
            event_id: Some("evt-pref-1".to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    db.execute_unprepared("SELECT COUNT(*) FROM acme_domain_outbox")
        .await
        .unwrap();
    db.execute_unprepared("SELECT COUNT(*) FROM acme_domain_inbox")
        .await
        .unwrap();
    db.execute_unprepared("SELECT COUNT(*) FROM acme_domain_watermark")
        .await
        .unwrap();
    assert!(
        db.execute_unprepared("SELECT COUNT(*) FROM kxed_domain_outbox")
            .await
            .is_err(),
        "default outbox table must not be created when prefix is overridden"
    );

    let store = SqlDomainEventStore::new((*db).clone())
        .with_table_prefix("acme")
        .unwrap();
    let now = kxed_utils::time::now_unix_ms_i64() + 10_000;
    let claimed = store
        .claim_outbox("relay-acme", now, now + 30_000, 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].event_id, "evt-pref-1");
    assert!(
        store
            .mark_sent("relay-acme", claimed[0].id, now + 100)
            .await
            .unwrap()
    );

    assert!(
        store
            .commit_inbox(InboxCommit {
                consumer_group: "cg-acme".to_owned(),
                source_service: "gw-orders".to_owned(),
                event_id: "evt-pref-1".to_owned(),
                event_name: "orders.created".to_owned(),
                outcome: InboxOutcome::Processed,
                versioned_key: Some(VersionedKey {
                    entity_key: "ord-pref-1".to_owned(),
                    schema_version: 1,
                    source_updated_at_ms: now,
                    force_override: false,
                }),
                processed_at_ms: now + 200,
            })
            .await
            .unwrap()
    );
    assert!(
        store
            .has_inbox_event("cg-acme", "gw-orders", "evt-pref-1")
            .await
            .unwrap()
    );
    assert!(
        store
            .get_watermark("cg-acme", "ord-pref-1")
            .await
            .unwrap()
            .is_some()
    );
    running.shutdown().await.unwrap();

    let custom = DomainEventTables::new("my_outbox", "my_inbox", "my_watermark").unwrap();
    let mut custom_run = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<EmptyAppMigrator>(MigrationLock::new("domain_events_custom")),
        )
        .plugin(DomainEventsPlugin::new("gw-orders").with_tables(custom))
        .boot()
        .await
        .unwrap();
    let custom_db = custom_run.require_state::<DatabaseConnection>().unwrap();
    custom_db
        .execute_unprepared("SELECT COUNT(*) FROM my_outbox")
        .await
        .unwrap();
    custom_db
        .execute_unprepared("SELECT COUNT(*) FROM my_inbox")
        .await
        .unwrap();
    custom_db
        .execute_unprepared("SELECT COUNT(*) FROM my_watermark")
        .await
        .unwrap();
    custom_run.shutdown().await.unwrap();

    assert!(DomainEventTables::new("a", "b", "A").is_err());
    let err = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(DomainEventsPlugin::new("gw-orders").with_table_prefix("bad-prefix"))
        .boot()
        .await
        .err()
        .expect("must reject invalid prefix");
    assert!(err.is_configuration(), "{err}");
}

#[tokio::test]
async fn claim_outbox_dead_letters_exhausted_pending_poison_pill_instead_of_reclaiming() {
    use crate::domain_events::types::{NewOutboxRecord, OutboxStatus};

    let store = SqlDomainEventStore::new(sqlite_db().await);
    let base = 1_700_000_000_000_i64;
    let inserted = store
        .insert_outbox(NewOutboxRecord {
            event_id: "evt-poison-1".to_owned(),
            source_service: "gw-orders".to_owned(),
            event_name: "orders.created".to_owned(),
            schema_version: 1,
            idempotency_key: "idem-poison-1".to_owned(),
            partition_key: "p1".to_owned(),
            entity_key: None,
            payload_json: "{}".to_owned(),
            occurred_at_ms: base,
            source_updated_at_ms: base,
            max_attempts: 2,
            created_at_ms: base,
            request_id: None,
            traceparent: None,
        })
        .await
        .unwrap();
    assert_eq!(inserted.attempts, 0);

    let r1 = store
        .claim_outbox("worker-1", base + 1_000, base + 2_000, 10)
        .await
        .unwrap();
    assert_eq!(r1.len(), 1);
    assert_eq!(r1[0].attempts, 1);

    let r2 = store
        .claim_outbox("worker-2", base + 3_000, base + 4_000, 10)
        .await
        .unwrap();
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].attempts, 2);

    let r3 = store
        .claim_outbox("worker-3", base + 5_000, base + 6_000, 10)
        .await
        .unwrap();
    assert!(
        r3.is_empty(),
        "exhausted pending record must not be reclaimed after max_attempts"
    );

    let dlq = store.list_dead_letters(10).await.unwrap();
    assert_eq!(dlq.len(), 1);
    assert_eq!(dlq[0].event_id, "evt-poison-1");
    assert_eq!(dlq[0].status, OutboxStatus::DeadLetter);
    assert_eq!(dlq[0].attempts, 2);
}

#[tokio::test]
async fn emit_in_tx_rejects_non_sql_store_and_writes_selected_sql_store() {
    use crate::domain_events::error::DomainEventError;
    use crate::domain_events::store::MemoryDomainEventStore;

    let db = sqlite_db().await;
    let sql = Arc::new(SqlDomainEventStore::new(db.clone()));
    let mem = Arc::new(MemoryDomainEventStore::new());
    let mem_svc = build_service(
        "gw-orders",
        Arc::clone(&mem) as Arc<dyn DomainEventStore>,
        Arc::new(MockTransport::new(0)),
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );
    let event = OrderCreated {
        order_id: "ord-tx".to_owned(),
        amount_cents: 10,
        revoked: false,
    };

    // 非 SQL 存储调用 emit_in_tx_with 必须在写前返回 Unsupported，且不向 SQL 表写入任何行。
    let tx = db.begin().await.unwrap();
    let err = mem_svc
        .emit_in_tx_with(
            &tx,
            &event,
            OutboxMeta {
                event_id: Some("evt-mem-tx".to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, DomainEventError::Unsupported(_)),
        "got {err:?}"
    );
    tx.commit().await.unwrap();

    let now = kxed_utils::time::now_unix_ms_i64() + 10_000;
    assert!(
        sql.claim_outbox("sql", now, now + 30_000, 10)
            .await
            .unwrap()
            .is_empty()
    );

    // SQL 存储对照组：emit_in_tx_with 正常写入已选 SQL 存储。
    let sql_svc = build_service(
        "gw-orders",
        Arc::clone(&sql) as Arc<dyn DomainEventStore>,
        Arc::new(MockTransport::new(0)),
        SubscriptionRegistry::new(),
        DomainEventsConfig::default(),
    );
    let tx = db.begin().await.unwrap();
    sql_svc
        .emit_in_tx_with(
            &tx,
            &event,
            OutboxMeta {
                event_id: Some("evt-sql-tx".to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let claimed = sql
        .claim_outbox("sql", now, now + 30_000, 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].event_id, "evt-sql-tx");
}
