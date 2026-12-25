//! 通用持久化 Signed Webhook Outbox：写库落队列 + `tokio::sync::Notify` 即时唤醒外呼 + HMAC-SHA256 签名 + 指数退避 + 脱敏留痕。
//! 支持按 `partition_key` 分道保序并发、动态签名密钥解析、投递前实时授权检查与不可盲目重试的 `Uncertain` 终态。

mod dispatch;
mod events;
mod hooks;
#[cfg(feature = "http-client")]
mod http;
pub mod inbound;
mod memory;
mod plugin;
mod signer;
#[cfg(feature = "webhook-sql")]
mod sql;
#[cfg(feature = "webhook-sql")]
mod sql_comments;
#[cfg(feature = "webhook-sql")]
mod sql_decode;
#[cfg(feature = "webhook-sql")]
mod sql_schema;
mod store_trait;
mod tables;
mod trace;
mod types;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_h2;
#[cfg(test)]
mod tests_prop;
#[cfg(all(test, feature = "webhook-sql", feature = "seaorm-sqlite"))]
mod tests_sql;

pub use events::{WebhookEvent, WebhookEventHook, WebhookEventKind, WebhookEventSink};
pub use hooks::{WebhookAuthDecision, WebhookDeliveryAuthorizer, WebhookSignerResolver};
#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub use http::HttpWebhookTransport;
pub use inbound::{
    InboundAuthMode, InboundClaimOutcome, InboundDedupeStore, InboundWebhookCredential,
    InboundWebhookCtx, InboundWebhookError, InboundWebhookSecretResolver, InboundWebhookVerifier,
    MemoryInboundDedupeStore, is_constant_time_eq, verify_inbound_webhook,
    verify_inbound_webhook_at,
};
#[cfg(feature = "webhook-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "webhook-sql")))]
pub use inbound::{
    SqlInboundDedupeStore, WEBHOOK_INBOUND_DEDUPE_TABLE, claim_inbound_dedupe_in_tx,
    inbound_dedupe_migrations, prune_expired_inbound_dedupe,
};
pub use memory::MemoryWebhookOutboxStore;
pub use plugin::{WebhookCapability, WebhookPlugin};
pub use signer::{
    REDACTED_HEADER_VALUE, WebhookSigner, is_sensitive_header_name, mask_header_map, mask_headers,
};
#[cfg(feature = "webhook-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "webhook-sql")))]
pub use sql::{
    SqlWebhookOutboxStore, webhook_outbox_migrations, webhook_outbox_migrations_with_tables,
};
pub use tables::{WEBHOOK_OUTBOX_TABLE, WebhookTables, WebhookTablesError};
pub use types::{
    OutboxTickReport, WebhookAttemptRecord, WebhookBackoffPolicy, WebhookDeliveryRequest,
    WebhookDeliveryResponse, WebhookDeliveryStatus, WebhookEnqueueRequest, WebhookOutboxError,
    WebhookOutboxRecord, WebhookOutboxStore, WebhookTransport, WebhookTransportError,
};

use dispatch::DeliveryEngine;
use kxed_core::TraceContext;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const DEFAULT_DELIVERY_CONCURRENCY: usize = 8;
static DELIVERY_SEQ: AtomicU64 = AtomicU64::new(1);

/// 持久化签名 Webhook Outbox 调度器：入队写库后通过 [`Notify`] 立即唤醒后台外呼，失败按指数退避重试，全程脱敏留痕。
pub struct SignedWebhookOutbox<S, T> {
    store: S,
    transport: T,
    signer: WebhookSigner,
    signer_resolver: Option<Arc<dyn WebhookSignerResolver>>,
    authorizer: Option<Arc<dyn WebhookDeliveryAuthorizer>>,
    event_sink: Option<Arc<dyn WebhookEventSink>>,
    policy: WebhookBackoffPolicy,
    concurrency: usize,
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
            signer_resolver: None,
            authorizer: None,
            event_sink: None,
            policy,
            concurrency: DEFAULT_DELIVERY_CONCURRENCY,
            notify: Arc::new(Notify::new()),
        }
    }

    /// 配置单批外呼的最大并发度（最小为 1，默认 8）。
    #[must_use]
    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.concurrency = concurrency.max(1);
        self
    }

    /// 注册动态签名器解析钩子：投递每条记录时动态选择签名密钥，未设置时沿用默认固定 `WebhookSigner`。
    #[must_use]
    pub fn with_signer_resolver(mut self, resolver: Arc<dyn WebhookSignerResolver>) -> Self {
        self.signer_resolver = Some(resolver);
        self
    }

    /// 注册投递前实时授权检查钩子：每次外呼前实时校验订阅/目标授权，支持 `Allow`/`Revoked`/`Defer`。
    #[must_use]
    pub fn with_authorizer(mut self, authorizer: Arc<dyn WebhookDeliveryAuthorizer>) -> Self {
        self.authorizer = Some(authorizer);
        self
    }

    /// 注册标准脱敏事件发射接收器（在入队、投递、重试、死信时触发）。
    #[must_use]
    pub fn with_event_sink(mut self, sink: Arc<dyn WebhookEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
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
        let started = std::time::Instant::now();
        let event_type = request.event_type.clone();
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
            partition_key: request.partition_key,
        };
        let res = self.store.enqueue(record).await;
        trace::record_webhook_op(
            "enqueue",
            &event_type,
            if res.is_ok() { "ok" } else { "error" },
            started,
            res.is_err(),
        );
        res?;
        if let Some(sink) = &self.event_sink {
            sink.emit(WebhookEvent::new(
                WebhookEventKind::Enqueued,
                id.clone(),
                event_type,
            ));
        }
        self.notify.notify_one();
        Ok(id)
    }

    /// 以当前时间领取并投递一批到期记录。
    pub async fn drain_once(&self) -> Result<OutboxTickReport, WebhookOutboxError> {
        self.drain_once_at(current_time_ms()).await
    }

    /// 以指定时间戳（毫秒）领取并投递一批到期记录，便于确定性测试指数退避与分道保序窗口。
    pub async fn drain_once_at(&self, now_ms: i64) -> Result<OutboxTickReport, WebhookOutboxError> {
        let batch = self.store.delivery_batch();
        let store = batch.as_deref().unwrap_or(&self.store);
        let due = store.claim_due(now_ms, self.policy.batch_size).await?;
        let engine = DeliveryEngine {
            store,
            transport: &self.transport,
            signer: &self.signer,
            signer_resolver: self.signer_resolver.as_ref(),
            authorizer: self.authorizer.as_ref(),
            event_sink: self.event_sink.as_ref(),
            policy: self.policy,
            concurrency: self.concurrency,
        };
        engine.drain_batch(due, now_ms).await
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

fn current_time_ms() -> i64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, kxed_utils::time::duration_ms_i64)
}

fn next_delivery_id(now_ms: i64) -> String {
    let seq = DELIVERY_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("whd_{now_ms:x}_{seq:08x}")
}
