use super::*;
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use std::time::{SystemTime, UNIX_EPOCH};

struct DelayedResponse {
    next: SqlWebhookOutboxStore,
    claimed: &'static str,
    status: u16,
}

impl WebhookTransport for DelayedResponse {
    fn send(
        &self,
        request: WebhookDeliveryRequest,
    ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>> {
        Box::pin(async move {
            assert_eq!(request.id, "head");
            let batch = self.next.claim_due(3, 1).await.unwrap();
            assert_eq!(batch.len(), 1);
            assert_eq!(batch[0].id, self.claimed);
            match self.status {
                200 => Ok(WebhookDeliveryResponse { status: 200 }),
                503 => Err(WebhookTransportError::retryable(Some(503), "busy")),
                status => Err(WebhookTransportError::permanent(Some(status), "rejected")),
            }
        })
    }
}

async fn run(db: &DatabaseConnection, status: u16, claimed: &'static str, same_owner: bool) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tables = WebhookTables::new(format!("wh_{claimed}_{stamp}")).unwrap();
    SqlWebhookOutboxStore::migrate_with_tables(db, &tables)
        .await
        .unwrap();
    let owner = SqlWebhookOutboxStore::new(db.clone())
        .with_tables(tables.clone())
        .unwrap()
        .with_lease_owner("worker")
        .with_lease_duration(Duration::from_millis(1));
    let next = if same_owner {
        owner.clone()
    } else {
        SqlWebhookOutboxStore::new(db.clone())
            .with_tables(tables.clone())
            .unwrap()
            .with_lease_owner("worker")
    };
    let mut head = sample_record("head", 0);
    head.next_attempt_at_ms = 2;
    if claimed == "tail" {
        head.partition_key = Some("orders".to_owned());
        let mut tail = sample_record("tail", 1);
        tail.partition_key = head.partition_key.clone();
        owner.enqueue(tail).await.unwrap();
    }
    owner.enqueue(head).await.unwrap();
    let store: Arc<dyn WebhookOutboxStore> = Arc::new(owner);
    let outbox = SignedWebhookOutbox::new(
        store.clone(),
        DelayedResponse {
            next,
            claimed,
            status,
        },
        WebhookSigner::new("test-key").unwrap(),
    );
    let result = outbox.drain_once_at(2).await;
    let record = store.get(claimed).await.unwrap().unwrap();
    assert_eq!(record.status, WebhookDeliveryStatus::Pending);
    assert!(record.attempt_history.is_empty());
    assert!(store.claim_due(3, 2).await.unwrap().is_empty());
    if claimed == "head" {
        assert!(matches!(result, Err(WebhookOutboxError::Store(_))));
    } else {
        assert_eq!(result.unwrap().retried, 1);
    }
    db.execute_unprepared(&format!("DROP TABLE {}", tables.outbox))
        .await
        .unwrap();
}

#[tokio::test]
async fn late_results_do_not_replace_the_next_delivery_attempt() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    for status in [200, 503, 400] {
        for same_owner in [false, true] {
            run(&db, status, "head", same_owner).await;
        }
    }
}

#[tokio::test]
async fn a_blocked_partition_cannot_release_a_reclaimed_tail() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    for same_owner in [false, true] {
        run(&db, 503, "tail", same_owner).await;
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn shared_database_webhook_outbox_respects_reassigned_leases() {
    let url = std::env::var("KXED_TEST_SEAORM_DATABASE_URL").unwrap();
    let db = Database::connect(url).await.unwrap();
    for same_owner in [false, true] {
        for status in [200, 503, 400] {
            run(&db, status, "head", same_owner).await;
        }
        run(&db, 503, "tail", same_owner).await;
    }
}
