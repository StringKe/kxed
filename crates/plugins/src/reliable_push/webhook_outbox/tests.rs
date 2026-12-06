use super::*;
use crate::proptest_support::run_cases;
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use futures_util::future::BoxFuture;
use kxed_core::crypto::WebhookScheme;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const NOTIFY_WAIT_LIMIT: Duration = Duration::from_secs(2);
const NOTIFY_IMMEDIATE_BUDGET: Duration = Duration::from_secs(1);
const WORKER_SETTLE_DELAY: Duration = Duration::from_millis(20);

struct ScriptedTransport {
    outcomes: Mutex<VecDeque<Result<WebhookDeliveryResponse, WebhookTransportError>>>,
    received: Mutex<Vec<WebhookDeliveryRequest>>,
    delivered_signal: Arc<Notify>,
}

impl ScriptedTransport {
    fn new(outcomes: Vec<Result<WebhookDeliveryResponse, WebhookTransportError>>) -> Self {
        Self {
            outcomes: Mutex::new(outcomes.into()),
            received: Mutex::new(Vec::new()),
            delivered_signal: Arc::new(Notify::new()),
        }
    }

    fn received(&self) -> Vec<WebhookDeliveryRequest> {
        self.received.lock().clone()
    }
}

impl WebhookTransport for Arc<ScriptedTransport> {
    fn send(
        &self,
        request: WebhookDeliveryRequest,
    ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>> {
        Box::pin(async move {
            self.received.lock().push(request);
            let outcome = self
                .outcomes
                .lock()
                .pop_front()
                .unwrap_or(Ok(WebhookDeliveryResponse { status: 200 }));
            self.delivered_signal.notify_waiters();
            outcome
        })
    }
}

#[tokio::test]
async fn enqueue_wakes_background_worker_immediately_via_notify() {
    let store = MemoryWebhookOutboxStore::new();
    let transport = Arc::new(ScriptedTransport::new(vec![Ok(WebhookDeliveryResponse {
        status: 202,
    })]));
    let signer = WebhookSigner::new("whsec_live_super_secret_key").expect("signer");
    let policy = WebhookBackoffPolicy {
        poll_interval: Duration::from_secs(60),
        ..WebhookBackoffPolicy::default()
    };
    let outbox = Arc::new(SignedWebhookOutbox::with_policy(
        store,
        Arc::clone(&transport),
        signer.clone(),
        policy,
    ));
    let cancel = CancellationToken::new();
    let worker = tokio::spawn({
        let outbox = Arc::clone(&outbox);
        let cancel = cancel.clone();
        async move { outbox.run(cancel).await }
    });

    tokio::task::yield_now().await;
    let started = Instant::now();
    let request = WebhookEnqueueRequest::json(
        "https://hooks.example.com/orders",
        "order.paid",
        &serde_json::json!({ "order_id": "ord_123" }),
    )
    .expect("json request")
    .with_id("delivery_notify_1");
    let id = outbox.enqueue(request).await.expect("enqueue");
    assert_eq!(id, "delivery_notify_1");

    tokio::time::timeout(NOTIFY_WAIT_LIMIT, transport.delivered_signal.notified())
        .await
        .expect("worker must wake immediately via Notify");
    assert!(
        started.elapsed() < NOTIFY_IMMEDIATE_BUDGET,
        "Notify wakeup should not wait for 60s poll_interval"
    );

    tokio::time::sleep(WORKER_SETTLE_DELAY).await;
    cancel.cancel();
    worker.await.expect("worker exit");

    let sent = transport.received();
    assert_eq!(sent.len(), 1);
    signer
        .verify(&sent[0].headers, &sent[0].body)
        .expect("HMAC-SHA256 signature must verify");
    assert_eq!(
        sent[0]
            .headers
            .get("idempotency-key")
            .and_then(|v| v.to_str().ok()),
        Some("delivery_notify_1")
    );
    let record = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(record.status, WebhookDeliveryStatus::Delivered);
    assert_eq!(record.last_status_code, Some(202));
}

#[test]
fn hmac_signer_round_trip_and_tamper_rejection() {
    let secret = "super_secret_signing_key_12345";
    let body = br#"{"event":"invoice.paid","amount":1999}"#;
    for (scheme, key) in [
        (WebhookScheme::Kxed, secret),
        (WebhookScheme::Stripe, "whsec_stripe_secret"),
        (WebhookScheme::Github, "github_secret"),
        (
            WebhookScheme::StandardWebhooks,
            "whsec_c2VjcmV0X2tleV8zMl9ieXRlcw==",
        ),
    ] {
        let signer = WebhookSigner::with_scheme(scheme, key).expect("signer");
        assert!(format!("{signer:?}").contains("[redacted]"));
        assert!(!format!("{signer:?}").contains(key));

        let headers = signer.sign_at(body, 1_700_000_000, "msg_001");
        signer
            .verify_at(&headers, body, 1_700_000_010)
            .expect("valid signature must verify");
        assert!(
            signer
                .verify_at(&headers, br#"{"event":"tampered"}"#, 1_700_000_010)
                .is_err(),
            "tampered body must fail for {scheme:?}"
        );
    }
}

#[tokio::test]
async fn exponential_backoff_retry_and_dead_letter_transitions() {
    let store = MemoryWebhookOutboxStore::new();
    let transport = Arc::new(ScriptedTransport::new(vec![
        Err(WebhookTransportError::retryable(
            Some(503),
            "upstream unavailable",
        )),
        Err(WebhookTransportError::retryable(Some(502), "bad gateway")),
        Ok(WebhookDeliveryResponse { status: 200 }),
        Err(WebhookTransportError::permanent(
            Some(400),
            "invalid payload",
        )),
    ]));
    let signer = WebhookSigner::new("retry_secret_key").unwrap();
    let policy = WebhookBackoffPolicy {
        max_attempts: 4,
        base_delay: Duration::from_millis(1_000),
        max_delay: Duration::from_millis(2_500),
        poll_interval: Duration::from_secs(30),
        batch_size: 10,
    };
    let outbox = SignedWebhookOutbox::with_policy(store, Arc::clone(&transport), signer, policy);

    let id = outbox
        .enqueue(WebhookEnqueueRequest::new(
            "https://hooks.example.com/retry",
            "payment.retry",
            br#"{"ok":true}"#.to_vec(),
        ))
        .await
        .unwrap();
    let created = outbox
        .store()
        .get(&id)
        .await
        .unwrap()
        .unwrap()
        .created_at_ms;

    let first = outbox.drain_once_at(created).await.unwrap();
    assert_eq!(first.retried, 1);
    let after_first = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(after_first.attempts, 1);
    assert_eq!(after_first.next_attempt_at_ms, created + 1_000);

    let too_early = outbox.drain_once_at(created + 999).await.unwrap();
    assert_eq!(too_early.claimed, 0);

    let second = outbox.drain_once_at(created + 1_000).await.unwrap();
    assert_eq!(second.retried, 1);
    let after_second = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(after_second.attempts, 2);
    assert_eq!(after_second.next_attempt_at_ms, created + 3_000);

    let third = outbox.drain_once_at(created + 3_000).await.unwrap();
    assert_eq!(third.delivered, 1);
    let after_third = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(after_third.status, WebhookDeliveryStatus::Delivered);
    assert_eq!(after_third.attempt_history.len(), 3);

    let dead_id = outbox
        .enqueue(WebhookEnqueueRequest::new(
            "https://hooks.example.com/bad",
            "payment.bad",
            br#"{}"#.to_vec(),
        ))
        .await
        .unwrap();
    let dead_created = outbox
        .store()
        .get(&dead_id)
        .await
        .unwrap()
        .unwrap()
        .created_at_ms;
    let dead_report = outbox.drain_once_at(dead_created).await.unwrap();
    assert_eq!(dead_report.dead_lettered, 1);
    let dead_rec = outbox.store().get(&dead_id).await.unwrap().unwrap();
    assert_eq!(dead_rec.status, WebhookDeliveryStatus::DeadLetter);
}

#[tokio::test]
async fn redacted_audit_trail_never_persists_plaintext_secrets_or_authorization() {
    let secret = "whsec_never_persist_this_secret";
    let bearer = "Bearer eyJhbGciOiJIUzI1NiJ9.super_secret_jwt";
    let api_key = "ak_live_9876543210abcdef";

    let store = MemoryWebhookOutboxStore::new();
    let transport = Arc::new(ScriptedTransport::new(vec![Err(
        WebhookTransportError::retryable(
            Some(500),
            "POST https://user:dbpass123@hooks.example.com/cb failed",
        ),
    )]));
    let signer = WebhookSigner::new(secret).unwrap();
    let outbox = SignedWebhookOutbox::new(store, transport, signer);

    let id = outbox
        .enqueue(
            WebhookEnqueueRequest::new(
                "https://hooks.example.com/cb",
                "user.created",
                br#"{"id":1}"#.to_vec(),
            )
            .with_header("Authorization", bearer)
            .with_header("X-Api-Key", api_key)
            .with_header("X-Trace-Id", "trace_abc123"),
        )
        .await
        .unwrap();

    let created = outbox
        .store()
        .get(&id)
        .await
        .unwrap()
        .unwrap()
        .created_at_ms;
    outbox.drain_once_at(created).await.unwrap();

    let record = outbox.store().get(&id).await.unwrap().unwrap();
    let serialized = serde_json::to_string(&record).unwrap();
    assert!(!serialized.contains(secret));
    assert!(!serialized.contains(bearer));
    assert!(!serialized.contains(api_key));
    assert!(!serialized.contains("dbpass123"));
    assert_eq!(
        record
            .headers_masked
            .get("authorization")
            .map(String::as_str),
        Some(REDACTED_HEADER_VALUE)
    );
    assert_eq!(
        record.headers_masked.get("x-api-key").map(String::as_str),
        Some(REDACTED_HEADER_VALUE)
    );
    assert_eq!(
        record.headers_masked.get("x-trace-id").map(String::as_str),
        Some("trace_abc123")
    );
    assert!(record.attempt_history[0]
        .request_headers_masked
        .contains_key("kxed-signature"));
}

#[cfg(all(feature = "reliable-push-sql", feature = "seaorm-sqlite"))]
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

#[test]
fn prop_webhook_signer_round_trip() {
    run_cases(256, 0x5748_5349_474e, |rng, seed| {
        let secret = rng.ident(12, 48);
        let body = rng.bytes(512);
        let ts = 1_000_000_000u64 + (rng.next_u64() % 1_000_000_000u64);
        let signer = WebhookSigner::new(&secret).expect("signer");
        let headers = signer.sign_at(&body, ts, "msg_prop");
        assert!(
            signer.verify_at(&headers, &body, ts).is_ok(),
            "signature verification failed for seed {seed}"
        );
    });
}

#[test]
fn prop_mask_headers_redacts_sensitive_values() {
    run_cases(256, 0x4d41_534b_4844, |rng, seed| {
        let secret_val = rng.ident(12, 48);
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("authorization"),
            HeaderValue::from_str(&format!("Bearer {secret_val}")).unwrap(),
        );
        headers.insert(
            HeaderName::from_static("x-webhook-secret"),
            HeaderValue::from_str(&secret_val).unwrap(),
        );
        headers.insert(
            HeaderName::from_static("x-custom-id"),
            HeaderValue::from_static("ok-value"),
        );
        let masked = mask_headers(&headers);
        assert_eq!(
            masked.get("authorization").map(String::as_str),
            Some(REDACTED_HEADER_VALUE),
            "authorization leaked for seed {seed}"
        );
        assert_eq!(
            masked.get("x-webhook-secret").map(String::as_str),
            Some(REDACTED_HEADER_VALUE),
            "secret leaked for seed {seed}"
        );
        assert_eq!(
            masked.get("x-custom-id").map(String::as_str),
            Some("ok-value")
        );
    });
}

#[test]
fn prop_backoff_is_monotonic_and_capped() {
    run_cases(256, 0x4241_434b_4f46, |rng, seed| {
        let base_ms = rng.range(1, 10_000) as u64;
        let max_ms = rng.range(10_000, 120_000) as u64;
        let attempt = rng.range(1, 16) as u32;
        let policy = WebhookBackoffPolicy {
            base_delay: Duration::from_millis(base_ms),
            max_delay: Duration::from_millis(max_ms),
            ..WebhookBackoffPolicy::default()
        };
        let current = policy.delay_for_attempt(attempt);
        let next = policy.delay_for_attempt(attempt + 1);
        assert!(current <= policy.max_delay, "seed {seed}");
        assert!(next <= policy.max_delay, "seed {seed}");
        assert!(current <= next, "seed {seed}");
    });
}
