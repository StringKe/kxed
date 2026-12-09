//! 通用持久化 Signed Webhook Outbox：写库落队列 + `tokio::sync::Notify` 即时唤醒外呼 + HMAC-SHA256 签名 + 指数退避 + 脱敏留痕。

#[cfg(feature = "http-client")]
mod http;
mod memory;
mod plugin;
mod signer;
#[cfg(feature = "webhook-sql")]
mod sql;
#[cfg(feature = "webhook-sql")]
mod sql_schema;
mod tables;
mod types;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_prop;
#[cfg(all(test, feature = "webhook-sql", feature = "seaorm-sqlite"))]
mod tests_sql;

#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub use http::HttpWebhookTransport;
pub use memory::MemoryWebhookOutboxStore;
pub use plugin::{WebhookCapability, WebhookPlugin};
pub use signer::{
    is_sensitive_header_name, mask_header_map, mask_headers, WebhookSigner, REDACTED_HEADER_VALUE,
};
#[cfg(feature = "webhook-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "webhook-sql")))]
pub use sql::{
    webhook_outbox_migrations, webhook_outbox_migrations_with_tables, SqlWebhookOutboxStore,
};
pub use tables::{WebhookTables, WebhookTablesError, WEBHOOK_OUTBOX_TABLE};
pub use types::{
    OutboxTickReport, WebhookAttemptRecord, WebhookBackoffPolicy, WebhookDeliveryRequest,
    WebhookDeliveryResponse, WebhookDeliveryStatus, WebhookEnqueueRequest, WebhookOutboxError,
    WebhookOutboxRecord, WebhookOutboxStore, WebhookTransport, WebhookTransportError,
};

use axum::http::{HeaderMap, HeaderName, HeaderValue};
use kxed_core::plugin::AppState;
use kxed_core::{RequestContext, TraceContext};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::Instrument as _;
use types::sanitize_error_text;

static DELIVERY_SEQ: AtomicU64 = AtomicU64::new(1);

/// 持久化签名 Webhook Outbox 调度器：入队写库后通过 [`Notify`] 立即唤醒后台外呼，失败按指数退避重试，全程脱敏留痕。
pub struct SignedWebhookOutbox<S, T> {
    store: S,
    transport: T,
    signer: WebhookSigner,
    policy: WebhookBackoffPolicy,
    notify: Arc<Notify>,
}

impl<S, T> SignedWebhookOutbox<S, T>
where
    S: WebhookOutboxStore,
    T: WebhookTransport,
{
    /// 构造默认退避策略的 Outbox 调度器。
    pub fn new(store: S, transport: T, signer: WebhookSigner) -> Self {
        Self::with_policy(store, transport, signer, WebhookBackoffPolicy::default())
    }

    /// 按自定义退避与轮询参数构造 Outbox 调度器。
    pub fn with_policy(
        store: S,
        transport: T,
        signer: WebhookSigner,
        policy: WebhookBackoffPolicy,
    ) -> Self {
        Self {
            store,
            transport,
            signer,
            policy,
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub fn signer(&self) -> &WebhookSigner {
        &self.signer
    }

    pub fn policy(&self) -> &WebhookBackoffPolicy {
        &self.policy
    }

    /// 暴露内部唤醒器，便于跨任务触发立即扫描。
    pub fn notifier(&self) -> &Arc<Notify> {
        &self.notify
    }

    /// 持久化一条待投递 Webhook 并立即唤醒后台外呼循环；敏感请求头在落库前自动脱敏，不落明文 secret/Authorization。
    pub async fn enqueue(
        &self,
        request: WebhookEnqueueRequest,
    ) -> Result<String, WebhookOutboxError> {
        if request.url.trim().is_empty() {
            return Err(WebhookOutboxError::InvalidRequest(
                "webhook url must not be empty".to_owned(),
            ));
        }
        let now_ms = current_time_ms();
        let id = request.id.unwrap_or_else(|| next_delivery_id(now_ms));
        let request_id = request
            .request_id
            .filter(|v| !v.trim().is_empty())
            .or_else(kxed_core::audit::current_request_id);
        let traceparent = request
            .traceparent
            .filter(|v| !v.trim().is_empty())
            .or_else(|| kxed_core::trace::current().map(TraceContext::to_traceparent));
        let record = WebhookOutboxRecord {
            id: id.clone(),
            url: request.url,
            event_type: request.event_type,
            payload: request.payload,
            headers_masked: mask_header_map(&request.headers),
            status: WebhookDeliveryStatus::Pending,
            attempts: 0,
            next_attempt_at_ms: now_ms,
            last_status_code: None,
            last_error: None,
            attempt_history: Vec::new(),
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            request_id,
            traceparent,
        };
        self.store.enqueue(record).await?;
        self.notify.notify_one();
        Ok(id)
    }

    /// 以当前时间领取并投递一批到期记录。
    pub async fn drain_once(&self) -> Result<OutboxTickReport, WebhookOutboxError> {
        self.drain_once_at(current_time_ms()).await
    }

    /// 以指定时间戳（毫秒）领取并投递一批到期记录，便于确定性测试指数退避与重试窗口。
    pub async fn drain_once_at(&self, now_ms: i64) -> Result<OutboxTickReport, WebhookOutboxError> {
        let due = self.store.claim_due(now_ms, self.policy.batch_size).await?;
        let mut report = OutboxTickReport {
            claimed: due.len(),
            ..OutboxTickReport::default()
        };
        for record in due {
            let attempt_no = record.attempts.saturating_add(1);
            let deliver_span = record
                .traceparent
                .as_deref()
                .and_then(TraceContext::from_traceparent)
                .and_then(|parent| kxed_core::trace::instrument(&parent, "outbox.deliver"))
                .unwrap_or_else(|| {
                    tracing::info_span!(
                        "outbox.deliver",
                        delivery_id = %record.id,
                        event_type = %record.event_type,
                        request_id = record.request_id.as_deref().unwrap_or("")
                    )
                });
            let (masked_headers, send_result) = async {
                let wire_headers = build_wire_headers(&record, &self.signer, now_ms);
                let masked_headers = mask_headers(&wire_headers);
                let delivery = WebhookDeliveryRequest {
                    id: record.id.clone(),
                    url: record.url.clone(),
                    event_type: record.event_type.clone(),
                    headers: wire_headers,
                    body: record.payload.clone(),
                };
                let outcome = match &record.request_id {
                    Some(req_id) => {
                        let req_ctx = RequestContext::new(req_id.clone(), AppState::default());
                        kxed_core::audit::within_request(req_ctx, self.transport.send(delivery))
                            .await
                    }
                    None => self.transport.send(delivery).await,
                };
                (masked_headers, outcome)
            }
            .instrument(deliver_span)
            .await;
            match send_result {
                Ok(response) => {
                    let attempt = WebhookAttemptRecord {
                        attempt: attempt_no,
                        attempted_at_ms: now_ms,
                        status_code: Some(response.status),
                        error: None,
                        request_headers_masked: masked_headers,
                        next_retry_at_ms: None,
                    };
                    self.store.mark_delivered(&record.id, attempt).await?;
                    report.delivered += 1;
                }
                Err(error) => {
                    let can_retry = error.retryable && attempt_no < self.policy.max_attempts;
                    let error_text = sanitize_error_text(&error.message);
                    if can_retry {
                        let delay_ms = self
                            .policy
                            .delay_for_attempt(attempt_no)
                            .as_millis()
                            .min(i64::MAX as u128) as i64;
                        let next_at = now_ms.saturating_add(delay_ms);
                        let attempt = WebhookAttemptRecord {
                            attempt: attempt_no,
                            attempted_at_ms: now_ms,
                            status_code: error.status,
                            error: Some(error_text),
                            request_headers_masked: masked_headers,
                            next_retry_at_ms: Some(next_at),
                        };
                        self.store
                            .schedule_retry(&record.id, next_at, attempt)
                            .await?;
                        report.retried += 1;
                    } else {
                        let attempt = WebhookAttemptRecord {
                            attempt: attempt_no,
                            attempted_at_ms: now_ms,
                            status_code: error.status,
                            error: Some(error_text),
                            request_headers_masked: masked_headers,
                            next_retry_at_ms: None,
                        };
                        self.store.mark_dead_letter(&record.id, attempt).await?;
                        report.dead_lettered += 1;
                    }
                }
            }
        }
        Ok(report)
    }

    /// 持续运行后台外呼循环：收到 `enqueue` 的 [`Notify`] 信号立即投递，空闲时按 `poll_interval` 兜底扫描。
    pub async fn run(&self, cancel: CancellationToken) {
        crate::outbox::run_relay_loop(
            self.policy.poll_interval,
            Arc::clone(&self.notify),
            cancel.cancelled(),
            || async {
                if let Err(error) = self.drain_once().await {
                    tracing::warn!(%error, "signed webhook outbox drain failed");
                }
            },
            || async {},
        )
        .await;
    }
}

fn build_wire_headers(
    record: &WebhookOutboxRecord,
    signer: &WebhookSigner,
    now_ms: i64,
) -> HeaderMap {
    let ts = (now_ms.max(0) / 1_000) as u64;
    let mut headers = signer.sign_at(&record.payload, ts, &record.id);
    if let Ok(value) = HeaderValue::try_from(record.id.as_str()) {
        headers.insert(HeaderName::from_static("idempotency-key"), value);
    }
    if !record.event_type.is_empty() {
        if let Ok(value) = HeaderValue::try_from(record.event_type.as_str()) {
            headers.insert(HeaderName::from_static("x-kxed-event"), value);
        }
    }
    headers
        .entry(HeaderName::from_static("content-type"))
        .or_insert(HeaderValue::from_static("application/json"));
    for (name, value) in &record.headers_masked {
        if is_sensitive_header_name(name) {
            continue;
        }
        if let (Ok(header_name), Ok(header_value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::try_from(value.as_str()),
        ) {
            headers.entry(header_name).or_insert(header_value);
        }
    }
    if let Some(request_id) = &record.request_id {
        if let Ok(value) = HeaderValue::try_from(request_id.as_str()) {
            headers
                .entry(HeaderName::from_static("x-request-id"))
                .or_insert(value);
        }
    }
    if let Some(traceparent) = kxed_core::trace::current()
        .map(TraceContext::to_traceparent)
        .or_else(|| record.traceparent.clone())
    {
        if let Ok(value) = HeaderValue::try_from(traceparent.as_str()) {
            headers
                .entry(HeaderName::from_static("traceparent"))
                .or_insert(value);
        }
    }
    headers
}

fn current_time_ms() -> i64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            elapsed.as_millis().min(i64::MAX as u128) as i64
        })
}

fn next_delivery_id(now_ms: i64) -> String {
    let seq = DELIVERY_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("whd_{now_ms:x}_{seq:08x}")
}
