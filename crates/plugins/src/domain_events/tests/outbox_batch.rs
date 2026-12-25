use super::sqlite_db;
use crate::domain_events::store::{
    DomainEventStore, SqlDomainEventStore, insert_outbox_batch_in_tx,
};
use crate::domain_events::types::NewOutboxRecord;
use sea_orm::TransactionTrait;

const NOW_MS: i64 = 1_700_000_000_000;

fn record(index: usize) -> NewOutboxRecord {
    NewOutboxRecord {
        event_id: format!("evt-{index}"),
        source_service: "gw-orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: format!("idem-{index}"),
        partition_key: "p1".to_owned(),
        entity_key: index.is_multiple_of(2).then(|| format!("ent-{index}")),
        payload_json: format!("{{\"index\":{index}}}"),
        occurred_at_ms: NOW_MS,
        source_updated_at_ms: NOW_MS,
        max_attempts: 3,
        created_at_ms: NOW_MS,
        request_id: None,
        traceparent: None,
    }
}

#[tokio::test]
async fn a_batch_across_statements_is_delivered_completely_and_in_order() {
    let db = sqlite_db().await;
    let store = SqlDomainEventStore::new(db.clone());
    let records: Vec<_> = (0..501).map(record).collect();

    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx(&tx, &[]).await.unwrap();
    insert_outbox_batch_in_tx(&tx, &records).await.unwrap();
    tx.commit().await.unwrap();

    let claimed = store
        .claim_outbox("relay", NOW_MS, NOW_MS + 30_000, 1_000)
        .await
        .unwrap();
    let delivered: Vec<_> = claimed
        .iter()
        .map(|row| (&row.event_id, &row.entity_key, &row.payload_json))
        .collect();
    let expected: Vec<_> = records
        .iter()
        .map(|row| (&row.event_id, &row.entity_key, &row.payload_json))
        .collect();
    assert_eq!(delivered, expected);
}

#[tokio::test]
async fn a_failing_row_reports_an_error_and_rollback_leaves_nothing() {
    let db = sqlite_db().await;
    let store = SqlDomainEventStore::new(db.clone());
    let mut records: Vec<_> = (0..501).map(record).collect();
    records[500].event_id = records[0].event_id.clone();

    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx(&tx, &records).await.unwrap_err();
    tx.rollback().await.unwrap();

    let claimed = store
        .claim_outbox("relay", NOW_MS, NOW_MS + 30_000, 1_000)
        .await
        .unwrap();
    assert!(claimed.is_empty());
}
