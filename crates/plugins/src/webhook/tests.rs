use super::*;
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

pub(super) struct ScriptedTransport {
    outcomes: Mutex<VecDeque<Result<WebhookDeliveryResponse, WebhookTransportError>>>,
    received: Mutex<Vec<WebhookDeliveryRequest>>,
    delivered_signal: Arc<Notify>,
}

impl ScriptedTransport {
    pub(super) fn new(
        outcomes: Vec<Result<WebhookDeliveryResponse, WebhookTransportError>>,
    ) -> Self {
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
    assert_eq!(
        outbox.drain_once_at(created + 999).await.unwrap().claimed,
        0
    );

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
    assert_eq!(
        outbox
            .drain_once_at(dead_created)
            .await
            .unwrap()
            .dead_lettered,
        1
    );
    assert_eq!(
        outbox.store().get(&dead_id).await.unwrap().unwrap().status,
        WebhookDeliveryStatus::DeadLetter
    );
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
    assert!(
        record.attempt_history[0]
            .request_headers_masked
            .contains_key("kxed-signature")
    );
}

#[tokio::test]
async fn enqueue_captures_request_id_and_traceparent_and_relays_headers() {
    let observed_scope = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    struct ScopeRecordingTransport {
        received: Mutex<Vec<WebhookDeliveryRequest>>,
        observed_scope: Arc<Mutex<Vec<Option<String>>>>,
    }
    impl WebhookTransport for Arc<ScopeRecordingTransport> {
        fn send(
            &self,
            request: WebhookDeliveryRequest,
        ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>> {
            Box::pin(async move {
                self.observed_scope
                    .lock()
                    .push(kxed_core::audit::current_request_id());
                self.received.lock().push(request);
                Ok(WebhookDeliveryResponse { status: 200 })
            })
        }
    }

    let store = MemoryWebhookOutboxStore::new();
    let transport = Arc::new(ScopeRecordingTransport {
        received: Mutex::new(Vec::new()),
        observed_scope: Arc::clone(&observed_scope),
    });
    let signer = WebhookSigner::new("whsec_trace_key_123456").expect("signer");
    let outbox = SignedWebhookOutbox::new(store, Arc::clone(&transport), signer);
    let tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let req_ctx =
        kxed_core::RequestContext::new("req-wh-trace-1", kxed_core::plugin::AppState::default());
    let id = kxed_core::audit::within_request(req_ctx, async {
        outbox
            .enqueue(
                WebhookEnqueueRequest::new(
                    "https://hooks.example.com/events",
                    "order.paid",
                    br#"{"ok":true}"#.to_vec(),
                )
                .with_traceparent(tp),
            )
            .await
            .unwrap()
    })
    .await;

    let stored = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(stored.request_id.as_deref(), Some("req-wh-trace-1"));
    assert_eq!(stored.traceparent.as_deref(), Some(tp));

    outbox.drain_once_at(stored.created_at_ms).await.unwrap();
    let sent = transport.received.lock().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]
            .headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok()),
        Some("req-wh-trace-1")
    );
    assert_eq!(
        sent[0]
            .headers
            .get("traceparent")
            .and_then(|v| v.to_str().ok()),
        Some(tp)
    );
    assert_eq!(
        observed_scope.lock().as_slice(),
        &[Some("req-wh-trace-1".to_owned())]
    );
}

#[tokio::test]
async fn drain_once_delivers_with_bounded_concurrency() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct SlowTrackingTransport {
        in_flight: AtomicUsize,
        peak: AtomicUsize,
        barrier: tokio::sync::Barrier,
    }
    impl WebhookTransport for Arc<SlowTrackingTransport> {
        fn send(
            &self,
            _request: WebhookDeliveryRequest,
        ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>> {
            Box::pin(async move {
                let active = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.peak.fetch_max(active, Ordering::SeqCst);
                self.barrier.wait().await;
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                Ok(WebhookDeliveryResponse { status: 200 })
            })
        }
    }

    let store = MemoryWebhookOutboxStore::new();
    let transport = Arc::new(SlowTrackingTransport {
        in_flight: AtomicUsize::new(0),
        peak: AtomicUsize::new(0),
        barrier: tokio::sync::Barrier::new(3),
    });
    let signer = WebhookSigner::new("whsec_conc_secret_123456").expect("signer");
    let outbox =
        SignedWebhookOutbox::new(store, Arc::clone(&transport), signer).with_concurrency(3);
    let mut created = 0;
    for i in 0..6 {
        let id = outbox
            .enqueue(WebhookEnqueueRequest::new(
                format!("https://hooks.example.com/{i}"),
                "order.paid",
                br#"{"ok":true}"#.to_vec(),
            ))
            .await
            .unwrap();
        created = outbox
            .store()
            .get(&id)
            .await
            .unwrap()
            .unwrap()
            .created_at_ms;
    }

    let report = tokio::time::timeout(NOTIFY_WAIT_LIMIT, outbox.drain_once_at(created))
        .await
        .expect("bounded concurrent drain must not deadlock on barrier")
        .unwrap();
    assert_eq!(report.claimed, 6);
    assert_eq!(report.delivered, 6);
    assert_eq!(transport.peak.load(Ordering::SeqCst), 3);
}
