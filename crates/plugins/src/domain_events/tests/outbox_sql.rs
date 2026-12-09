use super::{build_service, sqlite_db, MockTransport, OrderCreated};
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
async fn legacy_migration_upgrade_adds_trace_columns_and_roundtrips() {
    use crate::domain_events::store::{
        domain_events_migrations, DOMAIN_INBOX_TABLE, DOMAIN_OUTBOX_TABLE, DOMAIN_WATERMARK_TABLE,
    };
    use crate::seaorm::sea_orm_migration::async_trait::async_trait;
    use crate::seaorm::sea_orm_migration::{
        MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
    };
    use sea_orm::{ConnectOptions, Database, DbErr};

    struct LegacyDomainEventsTables;

    impl MigrationName for LegacyDomainEventsTables {
        fn name(&self) -> &str {
            "m20261208_000001_kxed_domain_events_tables"
        }
    }

    #[async_trait]
    impl MigrationTrait for LegacyDomainEventsTables {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            let db = manager.get_connection();
            db.execute_unprepared(&format!(
                "CREATE TABLE IF NOT EXISTS {DOMAIN_OUTBOX_TABLE} (\
                    id INTEGER PRIMARY KEY AUTOINCREMENT, \
                    event_id VARCHAR(128) NOT NULL, \
                    source_service VARCHAR(128) NOT NULL, \
                    event_name VARCHAR(255) NOT NULL, \
                    schema_version INT NOT NULL DEFAULT 1, \
                    idempotency_key VARCHAR(128) NOT NULL, \
                    partition_key VARCHAR(128) NOT NULL, \
                    entity_key VARCHAR(255) NULL, \
                    payload_json TEXT NOT NULL, \
                    occurred_at_ms BIGINT NOT NULL, \
                    source_updated_at_ms BIGINT NOT NULL, \
                    status VARCHAR(32) NOT NULL DEFAULT 'pending', \
                    attempts INT NOT NULL DEFAULT 0, \
                    max_attempts INT NOT NULL DEFAULT 8, \
                    next_attempt_at_ms BIGINT NOT NULL DEFAULT 0, \
                    lease_owner VARCHAR(128) NULL, \
                    lease_until_ms BIGINT NOT NULL DEFAULT 0, \
                    last_error VARCHAR(512) NULL, \
                    created_at_ms BIGINT NOT NULL, \
                    sent_at_ms BIGINT NULL, \
                    UNIQUE (event_id)\
                )"
            ))
            .await?;
            db.execute_unprepared(&format!(
                "CREATE TABLE IF NOT EXISTS {DOMAIN_INBOX_TABLE} (\
                    id INTEGER PRIMARY KEY AUTOINCREMENT, \
                    consumer_group VARCHAR(128) NOT NULL, \
                    source_service VARCHAR(128) NOT NULL, \
                    event_id VARCHAR(128) NOT NULL, \
                    event_name VARCHAR(255) NOT NULL, \
                    status VARCHAR(32) NOT NULL, \
                    processed_at_ms BIGINT NOT NULL, \
                    UNIQUE (consumer_group, source_service, event_id)\
                )"
            ))
            .await?;
            db.execute_unprepared(&format!(
                "CREATE TABLE IF NOT EXISTS {DOMAIN_WATERMARK_TABLE} (\
                    consumer_group VARCHAR(128) NOT NULL, \
                    entity_key VARCHAR(255) NOT NULL, \
                    schema_version INT NOT NULL, \
                    source_updated_at_ms BIGINT NOT NULL, \
                    updated_at_ms BIGINT NOT NULL, \
                    PRIMARY KEY (consumer_group, entity_key)\
                )"
            ))
            .await?;
            Ok(())
        }
    }

    struct LegacyMigrator;
    impl MigratorTrait for LegacyMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(LegacyDomainEventsTables)]
        }
    }

    struct UpgradedMigrator;
    impl MigratorTrait for UpgradedMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            domain_events_migrations()
        }
    }

    let mut opts = ConnectOptions::new("sqlite::memory:");
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();

    // 模拟已执行过旧迁移的持久库：三张表存在，但 outbox 缺少 request_id / traceparent 列。
    LegacyMigrator::up(&db, None).await.unwrap();
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));
    assert!(
        store.check_tables().await.is_err(),
        "旧库尚未补列前 check_tables 应失败"
    );

    // 升级执行完整 domain_events_migrations()：旧迁移被跳过，新迁移幂等补齐两列。
    UpgradedMigrator::up(&db, None).await.unwrap();
    store.check_tables().await.unwrap();

    // 验证升级后读写 request_id 与 traceparent 正常。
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
            request_id: Some("req-upgrade-01".to_owned()),
            traceparent: Some(traceparent.to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let now = kxed_utils::time::now_unix_ms_i64() + 10_000;
    let claimed = store
        .claim_outbox("relay-upgrade", now, now + 30_000, 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].event_id, "evt-trace-1");
    assert_eq!(claimed[0].request_id.as_deref(), Some("req-upgrade-01"));
    assert_eq!(claimed[0].traceparent.as_deref(), Some(traceparent));
}
