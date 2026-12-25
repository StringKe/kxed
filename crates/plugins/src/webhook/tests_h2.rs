//! H2 测试：分道保序并发（含队头阻塞不越队）、动态签名密钥解析、投递前实时授权与 `Uncertain` 不可重试死信硬线。

use super::*;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

struct RecordingTransport {
    sent: Mutex<Vec<WebhookDeliveryRequest>>,
    fail_ids: Mutex<BTreeMap<String, WebhookTransportError>>,
}

impl RecordingTransport {
    fn new() -> Self {
        Self {
            sent: Mutex::new(Vec::new()),
            fail_ids: Mutex::new(BTreeMap::new()),
        }
    }

    fn fail_once(&self, id: &str, err: WebhookTransportError) {
        self.fail_ids.lock().insert(id.to_owned(), err);
    }

    fn sent_ids(&self) -> Vec<String> {
        self.sent.lock().iter().map(|r| r.id.clone()).collect()
    }
}

impl WebhookTransport for Arc<RecordingTransport> {
    fn send(
        &self,
        request: WebhookDeliveryRequest,
    ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>> {
        let id = request.id.clone();
        self.sent.lock().push(request);
        let err = self.fail_ids.lock().remove(&id);
        Box::pin(async move {
            match err {
                Some(e) => Err(e),
                None => Ok(WebhookDeliveryResponse { status: 200 }),
            }
        })
    }
}

struct DynamicSignerResolver {
    secrets: BTreeMap<String, String>,
}

impl WebhookSignerResolver for DynamicSignerResolver {
    fn resolve<'a>(
        &'a self,
        record: &'a WebhookOutboxRecord,
    ) -> BoxFuture<'a, Result<WebhookSigner, WebhookOutboxError>> {
        let secret = record
            .partition_key
            .as_ref()
            .and_then(|k| self.secrets.get(k))
            .cloned()
            .unwrap_or_else(|| "fallback-secret-1234567890".to_owned());
        Box::pin(async move {
            WebhookSigner::new(&secret)
                .map_err(|err| WebhookOutboxError::InvalidRequest(err.to_string()))
        })
    }
}

struct ScriptedAuthorizer {
    decisions: Mutex<BTreeMap<String, WebhookAuthDecision>>,
    calls: AtomicUsize,
}

impl WebhookDeliveryAuthorizer for ScriptedAuthorizer {
    fn authorize<'a>(
        &'a self,
        record: &'a WebhookOutboxRecord,
    ) -> BoxFuture<'a, WebhookAuthDecision> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let decision = self
            .decisions
            .lock()
            .get(&record.id)
            .cloned()
            .unwrap_or(WebhookAuthDecision::Allow);
        Box::pin(async move { decision })
    }
}

#[tokio::test]
async fn partition_ordered_blocks_only_same_lane_on_head_retry() {
    let store = Arc::new(MemoryWebhookOutboxStore::new());
    let transport = Arc::new(RecordingTransport::new());
    transport.fail_once("a1", WebhookTransportError::retryable(Some(503), "temp"));
    let signer = WebhookSigner::new("test-webhook-secret-1234").unwrap();
    let outbox = SignedWebhookOutbox::new(Arc::clone(&store), Arc::clone(&transport), signer)
        .with_concurrency(4);

    outbox
        .enqueue(
            WebhookEnqueueRequest::new("https://a.example/hook", "ev", b"1")
                .with_id("a1")
                .with_partition_key("sub-a"),
        )
        .await
        .unwrap();
    outbox
        .enqueue(
            WebhookEnqueueRequest::new("https://a.example/hook", "ev", b"2")
                .with_id("a2")
                .with_partition_key("sub-a"),
        )
        .await
        .unwrap();
    outbox
        .enqueue(
            WebhookEnqueueRequest::new("https://b.example/hook", "ev", b"3")
                .with_id("b1")
                .with_partition_key("sub-b"),
        )
        .await
        .unwrap();

    let now = current_time_ms();
    let first = outbox.drain_once_at(now).await.unwrap();
    assert_eq!(first.retried, 1);
    assert_eq!(first.delivered, 1);
    let sent_first = transport.sent_ids();
    assert!(sent_first.contains(&"a1".to_owned()));
    assert!(sent_first.contains(&"b1".to_owned()));
    assert!(
        !sent_first.contains(&"a2".to_owned()),
        "a2 must not jump ahead of retrying a1"
    );

    // 退避窗口过后，a1 与 a2 按顺序依次送达。
    let second = outbox.drain_once_at(now + 5_000).await.unwrap();
    assert_eq!(second.delivered, 2);
    let sent_all = transport.sent_ids();
    let a1_second_pos = sent_all.iter().rposition(|id| id == "a1").unwrap();
    let a2_pos = sent_all.iter().position(|id| id == "a2").unwrap();
    assert!(a1_second_pos < a2_pos, "a1 must complete before a2");
}

#[tokio::test]
async fn dynamic_signer_resolver_and_live_authorizer_work_per_record() {
    let store = Arc::new(MemoryWebhookOutboxStore::new());
    let transport = Arc::new(RecordingTransport::new());
    let default_signer = WebhookSigner::new("default-secret-12345678").unwrap();
    let sub_secret = "subscription-specific-secret-9999";

    let mut secrets = BTreeMap::new();
    secrets.insert("sub-1".to_owned(), sub_secret.to_owned());
    let resolver = Arc::new(DynamicSignerResolver { secrets });

    let mut decisions = BTreeMap::new();
    decisions.insert(
        "revoked-1".to_owned(),
        WebhookAuthDecision::revoked("subscription disabled"),
    );
    decisions.insert(
        "deferred-1".to_owned(),
        WebhookAuthDecision::defer(Duration::from_secs(3), "auth db timeout"),
    );
    let authorizer = Arc::new(ScriptedAuthorizer {
        decisions: Mutex::new(decisions),
        calls: AtomicUsize::new(0),
    });

    let authorizer_trait: Arc<dyn WebhookDeliveryAuthorizer> = authorizer.clone();
    let outbox =
        SignedWebhookOutbox::new(Arc::clone(&store), Arc::clone(&transport), default_signer)
            .with_signer_resolver(resolver)
            .with_authorizer(authorizer_trait);

    outbox
        .enqueue(
            WebhookEnqueueRequest::new("https://a.example/hook", "order.paid", b"{\"id\":1}")
                .with_id("ok-1")
                .with_partition_key("sub-1"),
        )
        .await
        .unwrap();
    outbox
        .enqueue(
            WebhookEnqueueRequest::new("https://a.example/hook", "order.paid", b"{\"id\":2}")
                .with_id("revoked-1"),
        )
        .await
        .unwrap();
    outbox
        .enqueue(
            WebhookEnqueueRequest::new("https://a.example/hook", "order.paid", b"{\"id\":3}")
                .with_id("deferred-1"),
        )
        .await
        .unwrap();

    let now = current_time_ms();
    let report = outbox.drain_once_at(now).await.unwrap();
    assert_eq!(report.delivered, 1);
    assert_eq!(report.dead_lettered, 1);
    assert_eq!(report.retried, 1);
    assert_eq!(authorizer.calls.load(Ordering::SeqCst), 3);
    assert_eq!(transport.sent_ids(), vec!["ok-1".to_owned()]);

    // 验证 ok-1 确实由订阅专属密钥签名。
    {
        let sent = transport.sent.lock();
        let req = &sent[0];
        let verifier = WebhookSigner::new(sub_secret).unwrap();
        verifier
            .verify_at(&req.headers, &req.body, (now / 1_000) as u64)
            .unwrap();
    }

    let revoked = store.get("revoked-1").await.unwrap().unwrap();
    assert_eq!(revoked.status, WebhookDeliveryStatus::DeadLetter);
    assert!(revoked.last_error.as_deref().unwrap().contains("[revoked]"));

    let deferred = store.get("deferred-1").await.unwrap().unwrap();
    assert_eq!(deferred.status, WebhookDeliveryStatus::Pending);
    assert_eq!(deferred.next_attempt_at_ms, now + 3_000);
}

#[tokio::test]
async fn uncertain_transport_error_moves_directly_to_dead_letter_without_retry() {
    let store = Arc::new(MemoryWebhookOutboxStore::new());
    let transport = Arc::new(RecordingTransport::new());
    transport.fail_once(
        "pay-1",
        WebhookTransportError::uncertain(None, "read timed out after sending"),
    );
    let signer = WebhookSigner::new("test-webhook-secret-1234").unwrap();
    let outbox = SignedWebhookOutbox::new(Arc::clone(&store), Arc::clone(&transport), signer);

    outbox
        .enqueue(
            WebhookEnqueueRequest::new("https://pay.example/hook", "payout.sent", b"{}")
                .with_id("pay-1"),
        )
        .await
        .unwrap();

    let now = current_time_ms();
    let report = outbox.drain_once_at(now).await.unwrap();
    assert_eq!(report.dead_lettered, 1);
    assert_eq!(report.uncertain, 1);
    assert_eq!(report.retried, 0);

    let record = store.get("pay-1").await.unwrap().unwrap();
    assert_eq!(record.status, WebhookDeliveryStatus::DeadLetter);
    assert_eq!(record.attempts, 1);
    assert!(
        record
            .last_error
            .as_deref()
            .unwrap()
            .starts_with("[uncertain]")
    );
}
