//! Signed Webhook Outbox 的分道保序并发调度与单条投递结算。
//! 相同 `partition_key` 同一时刻最多 1 条在飞，前驱非终态（重试/暂缓）时立即阻塞同道后续并归还其租约，不同道按 `concurrency` 并发。

use super::hooks::{WebhookAuthDecision, WebhookDeliveryAuthorizer, WebhookSignerResolver};
use super::signer::{build_wire_headers, mask_headers, WebhookSigner};
use super::types::{
    sanitize_error_text, OutboxTickReport, WebhookAttemptRecord, WebhookBackoffPolicy,
    WebhookDeliveryRequest, WebhookOutboxError, WebhookOutboxRecord, WebhookOutboxStore,
    WebhookTransport,
};
use crate::outbox::format_uncertain_reason;
use futures_util::stream::{self, StreamExt as _};
use kxed_core::{RequestContext, TraceContext};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use tracing::Instrument as _;

pub(super) enum DeliveryOutcome {
    Delivered,
    Retried,
    DeadLettered,
    Uncertain,
}

impl DeliveryOutcome {
    fn is_terminal(&self) -> bool {
        !matches!(self, Self::Retried)
    }

    fn apply(&self, report: &mut OutboxTickReport) {
        match self {
            Self::Delivered => report.delivered += 1,
            Self::Retried => report.retried += 1,
            Self::DeadLettered => report.dead_lettered += 1,
            Self::Uncertain => {
                report.dead_lettered += 1;
                report.uncertain += 1;
            }
        }
    }
}

pub(super) struct DeliveryEngine<'a, S, T> {
    pub store: &'a S,
    pub transport: &'a T,
    pub signer: &'a WebhookSigner,
    pub signer_resolver: Option<&'a Arc<dyn WebhookSignerResolver>>,
    pub authorizer: Option<&'a Arc<dyn WebhookDeliveryAuthorizer>>,
    pub policy: WebhookBackoffPolicy,
    pub concurrency: usize,
}

impl<S, T> DeliveryEngine<'_, S, T>
where
    S: WebhookOutboxStore,
    T: WebhookTransport,
{
    pub(super) async fn drain_batch(
        &self,
        due: Vec<WebhookOutboxRecord>,
        now_ms: i64,
    ) -> Result<OutboxTickReport, WebhookOutboxError> {
        let mut report = OutboxTickReport {
            claimed: due.len(),
            ..OutboxTickReport::default()
        };
        if due.is_empty() {
            return Ok(report);
        }
        let has_partitions = due.iter().any(|r| r.partition_key.is_some());
        if !has_partitions {
            let mut results = stream::iter(due)
                .map(|record| self.deliver_record(record, now_ms))
                .buffer_unordered(self.concurrency);
            while let Some(outcome) = results.next().await {
                outcome?.apply(&mut report);
            }
            return Ok(report);
        }
        self.drain_partitioned(due, now_ms, &mut report).await?;
        Ok(report)
    }

    async fn drain_partitioned(
        &self,
        due: Vec<WebhookOutboxRecord>,
        now_ms: i64,
        report: &mut OutboxTickReport,
    ) -> Result<(), WebhookOutboxError> {
        let mut lanes: HashMap<String, VecDeque<WebhookOutboxRecord>> = HashMap::new();
        let mut ready: VecDeque<String> = VecDeque::new();
        for record in due {
            let lane_key = match &record.partition_key {
                Some(key) => format!("p:{key}"),
                None => format!("s:{}", record.id),
            };
            let entry = lanes.entry(lane_key.clone()).or_default();
            if entry.is_empty() {
                ready.push_back(lane_key);
            }
            entry.push_back(record);
        }
        // 同分道内部严格按 (created_at_ms, id) 升序投递，避免前驱退避后 next_attempt_at_ms 较晚而被后继越队。
        for queue in lanes.values_mut() {
            if queue.len() > 1 {
                queue.make_contiguous().sort_by(|a, b| {
                    a.created_at_ms
                        .cmp(&b.created_at_ms)
                        .then_with(|| a.id.cmp(&b.id))
                });
            }
        }

        let mut blocked_deferred_ids: Vec<String> = Vec::new();

        // 按波次从每个就绪道弹出 1 条并发执行，避免要求 `'static` 破坏签名，同时保证同道串行、跨道并发。
        while !ready.is_empty() {
            let mut wave: Vec<(String, WebhookOutboxRecord)> =
                Vec::with_capacity(self.concurrency.min(ready.len()));
            while wave.len() < self.concurrency {
                let Some(lane_key) = ready.pop_front() else {
                    break;
                };
                if let Some(record) = lanes.get_mut(&lane_key).and_then(VecDeque::pop_front) {
                    wave.push((lane_key, record));
                }
            }
            if wave.is_empty() {
                break;
            }
            let wave_outcomes: Vec<(String, Result<DeliveryOutcome, WebhookOutboxError>)> =
                stream::iter(wave)
                    .map(|(lane_key, record)| async move {
                        let outcome = self.deliver_record(record, now_ms).await;
                        (lane_key, outcome)
                    })
                    .buffer_unordered(self.concurrency)
                    .collect()
                    .await;
            for (lane_key, outcome) in wave_outcomes {
                let outcome = outcome?;
                outcome.apply(report);
                if outcome.is_terminal() {
                    if lanes.get(&lane_key).is_some_and(|q| !q.is_empty()) {
                        ready.push_back(lane_key);
                    }
                } else if let Some(remaining) = lanes.remove(&lane_key) {
                    // 前驱未终态（退避重试/暂缓）：本轮严禁越队投递，立即归还同道后续记录租约。
                    blocked_deferred_ids.extend(remaining.into_iter().map(|r| r.id));
                }
            }
        }
        if !blocked_deferred_ids.is_empty() {
            self.store.release_claimed(&blocked_deferred_ids).await?;
        }
        Ok(())
    }

    pub(super) async fn deliver_record(
        &self,
        record: WebhookOutboxRecord,
        now_ms: i64,
    ) -> Result<DeliveryOutcome, WebhookOutboxError> {
        let attempt_no = record.attempts.saturating_add(1);
        if let Some(authorizer) = self.authorizer {
            match authorizer.authorize(&record).await {
                WebhookAuthDecision::Allow => {}
                WebhookAuthDecision::Revoked { reason } => {
                    let attempt = WebhookAttemptRecord {
                        attempt: attempt_no,
                        attempted_at_ms: now_ms,
                        status_code: None,
                        error: Some(sanitize_error_text(&format!("[revoked] {reason}"))),
                        request_headers_masked: BTreeMap::new(),
                        next_retry_at_ms: None,
                    };
                    self.store.mark_dead_letter(&record.id, attempt).await?;
                    return Ok(DeliveryOutcome::DeadLettered);
                }
                WebhookAuthDecision::Defer {
                    retry_after,
                    reason,
                } => {
                    let delay_ms = retry_after.as_millis().min(i64::MAX as u128) as i64;
                    let next_at = now_ms.saturating_add(delay_ms.max(1));
                    let attempt = WebhookAttemptRecord {
                        attempt: attempt_no,
                        attempted_at_ms: now_ms,
                        status_code: None,
                        error: Some(sanitize_error_text(&format!("[deferred] {reason}"))),
                        request_headers_masked: BTreeMap::new(),
                        next_retry_at_ms: Some(next_at),
                    };
                    self.store
                        .schedule_retry(&record.id, next_at, attempt)
                        .await?;
                    return Ok(DeliveryOutcome::Retried);
                }
            }
        }

        let resolved_signer = match self.signer_resolver {
            Some(resolver) => match resolver.resolve(&record).await {
                Ok(signer) => Some(signer),
                Err(error) => {
                    return self
                        .settle_retry_or_dead(
                            &record.id,
                            attempt_no,
                            now_ms,
                            None,
                            &error.to_string(),
                            true,
                            false,
                            BTreeMap::new(),
                        )
                        .await;
                }
            },
            None => None,
        };
        let active_signer = resolved_signer.as_ref().unwrap_or(self.signer);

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
            let wire_headers = build_wire_headers(&record, active_signer, now_ms);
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
                    let req_ctx = RequestContext::for_audit(req_id.clone());
                    kxed_core::audit::within_request(req_ctx, self.transport.send(delivery)).await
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
                Ok(DeliveryOutcome::Delivered)
            }
            Err(error) => {
                self.settle_retry_or_dead(
                    &record.id,
                    attempt_no,
                    now_ms,
                    error.status,
                    &error.message,
                    error.retryable,
                    error.uncertain,
                    masked_headers,
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn settle_retry_or_dead(
        &self,
        id: &str,
        attempt_no: u32,
        now_ms: i64,
        status: Option<u16>,
        raw_message: &str,
        retryable: bool,
        uncertain: bool,
        masked_headers: BTreeMap<String, String>,
    ) -> Result<DeliveryOutcome, WebhookOutboxError> {
        // Uncertain 终态硬线：严禁重试，直接进死信等待人工核对。
        if uncertain {
            let error_text = sanitize_error_text(&format_uncertain_reason(raw_message));
            let attempt = WebhookAttemptRecord {
                attempt: attempt_no,
                attempted_at_ms: now_ms,
                status_code: status,
                error: Some(error_text),
                request_headers_masked: masked_headers,
                next_retry_at_ms: None,
            };
            self.store.mark_dead_letter(id, attempt).await?;
            return Ok(DeliveryOutcome::Uncertain);
        }
        let can_retry = retryable && attempt_no < self.policy.max_attempts;
        let error_text = sanitize_error_text(raw_message);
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
                status_code: status,
                error: Some(error_text),
                request_headers_masked: masked_headers,
                next_retry_at_ms: Some(next_at),
            };
            self.store.schedule_retry(id, next_at, attempt).await?;
            Ok(DeliveryOutcome::Retried)
        } else {
            let attempt = WebhookAttemptRecord {
                attempt: attempt_no,
                attempted_at_ms: now_ms,
                status_code: status,
                error: Some(error_text),
                request_headers_masked: masked_headers,
                next_retry_at_ms: None,
            };
            self.store.mark_dead_letter(id, attempt).await?;
            Ok(DeliveryOutcome::DeadLettered)
        }
    }
}
