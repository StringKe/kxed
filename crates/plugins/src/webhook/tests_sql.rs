use super::tests::ScriptedTransport;
use super::*;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

fn sample_record(id: &str, now_ms: i64) -> WebhookOutboxRecord {
    WebhookOutboxRecord {
        id: id.to_owned(),
        url: format!("https://hooks.example.com/{id}"),
        event_type: "order.created".to_owned(),
        payload: br#"{"ok":true}"#.to_vec(),
        headers_masked: Default::default(),
        status: WebhookDeliveryStatus::Pending,
        attempts: 0,
        next_attempt_at_ms: now_ms,
        last_status_code: None,
        last_error: None,
        attempt_history: Vec::new(),
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
        request_id: None,
        traceparent: None,
    }
}

#[tokio::test]
async fn sql_webhook_outbox_store_persists_and_delivers() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlWebhookOutboxStore::migrate(&db).await.unwrap();
    let store = SqlWebhookOutboxStore::new(db);
    let transport = Arc::new(ScriptedTransport::new(vec![
        Err(WebhookTransportError::retryable(Some(503), "busy")),
        Ok(WebhookDeliveryResponse { status: 200 }),
    ]));
    let signer = WebhookSigner::new("sql_webhook_secret").unwrap();
    let outbox = SignedWebhookOutbox::new(store, transport, signer);

    let id = outbox
        .enqueue(
            WebhookEnqueueRequest::new(
                "https://hooks.example.com/sql",
                "order.created",
                br#"{"sql":true}"#.to_vec(),
            )
            .with_header("Authorization", "Bearer top_secret_value")
            .with_header("X-Tenant", "t_01"),
        )
        .await
        .unwrap();

    let rec = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(
        rec.headers_masked.get("authorization").map(String::as_str),
        Some(REDACTED_HEADER_VALUE)
    );
    outbox.drain_once_at(rec.created_at_ms).await.unwrap();
    let retrying = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(retrying.status, WebhookDeliveryStatus::Pending);
    assert_eq!(retrying.attempts, 1);

    outbox
        .drain_once_at(retrying.next_attempt_at_ms)
        .await
        .unwrap();
    let done = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(done.status, WebhookDeliveryStatus::Delivered);
    assert_eq!(done.attempts, 2);
    assert_eq!(done.attempt_history.len(), 2);
}

#[tokio::test]
async fn sql_webhook_outbox_multi_instance_claims_are_mutually_exclusive() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlWebhookOutboxStore::migrate(&db).await.unwrap();
    let store_a = SqlWebhookOutboxStore::new(db.clone())
        .with_lease_owner("replica-a")
        .with_lease_duration(Duration::from_secs(30));
    let store_b = SqlWebhookOutboxStore::new(db)
        .with_lease_owner("replica-b")
        .with_lease_duration(Duration::from_secs(30));

    let now_ms = 1_700_000_000_000;
    for idx in 0..3 {
        store_a
            .enqueue(sample_record(&format!("wh_seq_{idx}"), now_ms + idx))
            .await
            .unwrap();
    }

    let claimed_a = store_a.claim_due(now_ms + 10, 2).await.unwrap();
    let claimed_b = store_b.claim_due(now_ms + 10, 2).await.unwrap();
    let claimed_c = store_b.claim_due(now_ms + 10, 2).await.unwrap();

    assert_eq!(claimed_a.len(), 2);
    assert_eq!(claimed_b.len(), 1);
    assert!(claimed_c.is_empty());

    let ids_a: BTreeSet<String> = claimed_a.into_iter().map(|r| r.id).collect();
    let ids_b: BTreeSet<String> = claimed_b.into_iter().map(|r| r.id).collect();
    assert!(ids_a.is_disjoint(&ids_b));
    assert_eq!(ids_a.len() + ids_b.len(), 3);

    for idx in 0..6 {
        store_a
            .enqueue(sample_record(&format!("wh_race_{idx}"), now_ms + 100 + idx))
            .await
            .unwrap();
    }
    let (race_a, race_b) = tokio::join!(
        store_a.claim_due(now_ms + 200, 6),
        store_b.claim_due(now_ms + 200, 6)
    );
    let race_a = race_a.unwrap();
    let race_b = race_b.unwrap();
    let race_ids_a: BTreeSet<String> = race_a.into_iter().map(|r| r.id).collect();
    let race_ids_b: BTreeSet<String> = race_b.into_iter().map(|r| r.id).collect();
    assert!(race_ids_a.is_disjoint(&race_ids_b));
    assert_eq!(race_ids_a.len() + race_ids_b.len(), 6);
}

#[tokio::test]
async fn sql_webhook_outbox_expired_lease_is_reclaimed_by_other_instance() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlWebhookOutboxStore::migrate(&db).await.unwrap();
    let store_a = SqlWebhookOutboxStore::new(db.clone())
        .with_lease_owner("replica-a")
        .with_lease_duration(Duration::from_millis(5_000));
    let store_b = SqlWebhookOutboxStore::new(db)
        .with_lease_owner("replica-b")
        .with_lease_duration(Duration::from_millis(5_000));

    let t0 = 1_700_000_001_000;
    store_a
        .enqueue(sample_record("wh_expire_1", t0))
        .await
        .unwrap();

    // replica-a 认领后模拟崩溃（未结算）
    let first = store_a.claim_due(t0, 4).await.unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, "wh_expire_1");

    // 租约尚未到期前，replica-b 不可重复认领
    let before_expiry = store_b.claim_due(t0 + 4_999, 4).await.unwrap();
    assert!(before_expiry.is_empty());

    // 租约到期后，replica-b 成功回收并完成投递
    let reclaimed = store_b.claim_due(t0 + 5_000, 4).await.unwrap();
    assert_eq!(reclaimed.len(), 1);
    assert_eq!(reclaimed[0].id, "wh_expire_1");

    store_b
        .mark_delivered(
            "wh_expire_1",
            WebhookAttemptRecord {
                attempt: 1,
                attempted_at_ms: t0 + 5_001,
                status_code: Some(200),
                error: None,
                request_headers_masked: Default::default(),
                next_retry_at_ms: None,
            },
        )
        .await
        .unwrap();

    let after_done = store_a.claim_due(t0 + 20_000, 4).await.unwrap();
    assert!(after_done.is_empty());
    let done = store_b.get("wh_expire_1").await.unwrap().unwrap();
    assert_eq!(done.status, WebhookDeliveryStatus::Delivered);
}

#[tokio::test]
async fn legacy_webhook_outbox_migration_upgrade_adds_trace_columns() {
    use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbErr};
    use sea_orm_migration::async_trait::async_trait;
    use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

    struct LegacyWebhookOutboxTable;

    impl MigrationName for LegacyWebhookOutboxTable {
        fn name(&self) -> &str {
            "m20261206_000001_kxed_webhook_outbox"
        }
    }

    #[async_trait]
    impl MigrationTrait for LegacyWebhookOutboxTable {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            manager
                .get_connection()
                .execute_unprepared(&format!(
                    "CREATE TABLE IF NOT EXISTS {WEBHOOK_OUTBOX_TABLE} (\
                        id TEXT NOT NULL PRIMARY KEY, \
                        url TEXT NOT NULL, \
                        event_type TEXT NOT NULL, \
                        payload BLOB NOT NULL, \
                        headers_masked TEXT NOT NULL, \
                        status TEXT NOT NULL, \
                        attempts INTEGER NOT NULL DEFAULT 0, \
                        next_attempt_at_ms BIGINT NOT NULL, \
                        lease_owner TEXT NULL, \
                        lease_until_ms BIGINT NULL, \
                        last_status_code INTEGER NULL, \
                        last_error TEXT NULL, \
                        attempt_history TEXT NOT NULL, \
                        created_at_ms BIGINT NOT NULL, \
                        updated_at_ms BIGINT NOT NULL\
                    )"
                ))
                .await?;
            Ok(())
        }
    }

    struct LegacyMigrator;
    impl MigratorTrait for LegacyMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(LegacyWebhookOutboxTable)]
        }
    }

    struct UpgradedMigrator;
    impl MigratorTrait for UpgradedMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            webhook_outbox_migrations()
        }
    }

    let mut opts = ConnectOptions::new("sqlite::memory:");
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();

    LegacyMigrator::up(&db, None).await.unwrap();
    UpgradedMigrator::up(&db, None).await.unwrap();

    let store = SqlWebhookOutboxStore::new(db);
    let mut rec = sample_record("wh_trace_1", 1_700_000_002_000);
    rec.request_id = Some("req-wh-01".to_owned());
    rec.traceparent = Some("00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01".to_owned());
    store.enqueue(rec.clone()).await.unwrap();

    let loaded = store.get("wh_trace_1").await.unwrap().unwrap();
    assert_eq!(loaded.request_id, rec.request_id);
    assert_eq!(loaded.traceparent, rec.traceparent);
}
