use super::outbox_ordering::{BASE_MS, LEASE_MS, make_record};
use super::sqlite_db;
use crate::domain_events::store::{
    DomainEventStore, SqlDomainEventStore, domain_events_migrations,
    insert_outbox_batch_in_tx_with_table,
};
use crate::domain_events::types::NewOutboxRecord;
use sea_orm::{ConnectionTrait, TransactionTrait};
use sea_orm_migration::SchemaManager;

#[tokio::test]
async fn sqlite_legacy_empty_partition_key_and_long_entity_key_preserve_order() {
    let db = sqlite_db().await;
    let store_a = SqlDomainEventStore::new(db.clone());
    let store_b = SqlDomainEventStore::new(db.clone());

    // 1. 模拟存量/旧生产者直接写入的空 partition_key 行（同一 entity_key = "order-legacy"）。
    db.execute_unprepared(
        "INSERT INTO kxed_domain_outbox \
         (id, event_id, source_service, event_name, schema_version, idempotency_key, \
          partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
          status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
          last_error, created_at_ms, sent_at_ms, request_id, traceparent) VALUES \
         (100, 'leg-1', 'shop', 'order.changed', 1, 'leg-1', '', 'order-legacy', '{}', 1700000000000, 1700000000000, 'pending', 0, 5, 1700000000000, NULL, 0, NULL, 1700000000000, NULL, NULL, NULL), \
         (101, 'leg-2', 'shop', 'order.changed', 1, 'leg-2', '', 'order-legacy', '{}', 1700000000000, 1700000000000, 'pending', 0, 5, 1700000000000, NULL, 0, NULL, 1700000000000, NULL, NULL, NULL)",
    )
    .await
    .unwrap();

    // 再由新版写入同 entity_key 的第三条（新写入归一化落成 partition_key = 'order-legacy'）。
    let mut mixed_new = make_record("leg-3-new", "", 5);
    mixed_new.entity_key = Some("order-legacy".to_owned());
    store_a.insert_outbox(mixed_new).await.unwrap();

    let claimed_a = store_a
        .claim_outbox("relay-a", BASE_MS, BASE_MS + LEASE_MS, 1)
        .await
        .unwrap();
    assert_eq!(claimed_a.len(), 1);
    assert_eq!(claimed_a[0].event_id, "leg-1");

    // A 持租期间，B 不得越过同实体的旧空键行 leg-2，也不得越过新版归一化的 leg-3-new。
    let claimed_b = store_b
        .claim_outbox("relay-b", BASE_MS + 1, BASE_MS + LEASE_MS, 10)
        .await
        .unwrap();
    assert!(
        claimed_b.is_empty(),
        "second relay must not bypass legacy empty-key head: {claimed_b:?}"
    );
    assert!(
        store_a
            .mark_sent("relay-a", claimed_a[0].id, BASE_MS + 2)
            .await
            .unwrap()
    );
    let claimed_rest = store_b
        .claim_outbox("relay-b", BASE_MS + 3, BASE_MS + LEASE_MS, 10)
        .await
        .unwrap();
    let rest_ids: Vec<&str> = claimed_rest.iter().map(|r| r.event_id.as_str()).collect();
    assert_eq!(rest_ids, vec!["leg-2", "leg-3-new"]);
    for row in claimed_rest {
        assert!(
            store_b
                .mark_sent("relay-b", row.id, BASE_MS + 4)
                .await
                .unwrap()
        );
    }

    // 2. 长实体键（129..=255 字符）且 partition_key 为空：写入不报错不截断，两个中继同样保序。
    let long_key = "x".repeat(255);
    let mut long_1 = make_record("long-1", "", 5);
    long_1.entity_key = Some(long_key.clone());
    let mut long_2 = make_record("long-2", "", 5);
    long_2.entity_key = Some(long_key.clone());
    let inserted_1 = store_a.insert_outbox(long_1).await.unwrap();
    let inserted_2 = store_a.insert_outbox(long_2).await.unwrap();
    assert_eq!(inserted_1.partition_key, "");
    assert_eq!(inserted_1.entity_key.as_deref(), Some(long_key.as_str()));
    assert_eq!(inserted_2.entity_key.as_deref(), Some(long_key.as_str()));

    let c1 = store_a
        .claim_outbox("relay-a", BASE_MS + 10, BASE_MS + LEASE_MS, 1)
        .await
        .unwrap();
    assert_eq!(c1.len(), 1);
    assert_eq!(c1[0].event_id, "long-1");
    let c2 = store_b
        .claim_outbox("relay-b", BASE_MS + 11, BASE_MS + LEASE_MS, 10)
        .await
        .unwrap();
    assert!(
        c2.is_empty(),
        "second relay must not bypass long entity_key head: {c2:?}"
    );
}

#[tokio::test]
async fn sqlite_wrong_column_partition_index_rejected_without_dropping() {
    let db = sqlite_db().await;
    db.execute_unprepared("DROP INDEX kxed_domain_outbox_partition")
        .await
        .unwrap();
    db.execute_unprepared(
        "CREATE INDEX kxed_domain_outbox_partition ON kxed_domain_outbox (status, id)",
    )
    .await
    .unwrap();

    // 1. 迁移必须拒绝同名错列索引，且不自动删除。
    let manager = SchemaManager::new(&db);
    let migrations = domain_events_migrations();
    let mig_err = migrations[2].up(&manager).await.unwrap_err().to_string();
    assert!(
        mig_err.contains("status, id") && mig_err.contains("status, partition_key, id"),
        "migration error must state found vs expected columns: {mig_err}"
    );
    assert!(
        crate::seaorm::index_exists(&db, "kxed_domain_outbox", "kxed_domain_outbox_partition")
            .await
            .unwrap(),
        "wrong index must not be auto-dropped"
    );

    // 2. 启动检查与领取前校验同样拒绝同名错列索引。
    let store = SqlDomainEventStore::new(db.clone());
    let check_err = store.check_tables().await.unwrap_err().to_string();
    assert!(
        check_err.contains("status, id") && check_err.contains("status, partition_key, id"),
        "check_tables must reject wrong-column index: {check_err}"
    );
    let claim_err = store
        .claim_outbox("relay-1", BASE_MS, BASE_MS + LEASE_MS, 10)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        claim_err.contains("status, id") && claim_err.contains("status, partition_key, id"),
        "claim_outbox must reject wrong-column index: {claim_err}"
    );
}

#[tokio::test]
async fn sqlite_startup_auto_migrate_refuses_building_partition_index_on_existing_table() {
    let db = sqlite_db().await;
    db.execute_unprepared("DROP INDEX kxed_domain_outbox_partition")
        .await
        .unwrap();

    let manager = SchemaManager::new(&db);
    let migrations = domain_events_migrations();

    // 启动期自动迁移作用域内：拒绝为已有表补建索引，且索引仍不存在。
    let err = crate::seaorm::within_startup_auto_migrate(migrations[2].up(&manager))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("missing required ordering index"),
        "startup auto-migrate must fail with missing required ordering index: {err}"
    );
    assert!(
        !crate::seaorm::index_exists(&db, "kxed_domain_outbox", "kxed_domain_outbox_partition")
            .await
            .unwrap(),
        "startup auto-migrate must not create partition index on existing table"
    );

    // 显式迁移路径：正常创建并可幂等重复执行。
    migrations[2].up(&manager).await.unwrap();
    migrations[2].up(&manager).await.unwrap();
    assert!(
        crate::seaorm::index_exists(&db, "kxed_domain_outbox", "kxed_domain_outbox_partition")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn sqlite_held_hot_key_does_not_starve_other_keys() {
    let db = sqlite_db().await;
    let store_a = SqlDomainEventStore::new(db.clone());
    let store_b = SqlDomainEventStore::new(db.clone());

    let mut batch: Vec<NewOutboxRecord> = (0..15)
        .map(|i| make_record(&format!("hot-{i:02}"), "hot", 5))
        .collect();
    batch.push(make_record("other-1", "other-a", 5));
    batch.push(make_record("other-2", "other-b", 5));
    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx_with_table(&tx, &store_a.tables().outbox, &batch)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // A 领走 hot-00 持租。
    let c1 = store_a
        .claim_outbox("relay-a", BASE_MS, BASE_MS + LEASE_MS, 1)
        .await
        .unwrap();
    assert_eq!(c1.len(), 1);
    assert_eq!(c1[0].event_id, "hot-00");

    // B 即使 batch_size 小于 hot 积压数，也必须跳过被阻塞的 hot 领到 other-1 和 other-2。
    let c2 = store_b
        .claim_outbox("relay-b", BASE_MS + 1, BASE_MS + LEASE_MS, 5)
        .await
        .unwrap();
    let ids: Vec<&str> = c2.iter().map(|r| r.event_id.as_str()).collect();
    assert_eq!(ids, vec!["other-1", "other-2"]);
}
