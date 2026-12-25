//! Signed Webhook 投递结果分类与重试/死信/Uncertain 结算逻辑。

use super::DeliveryEngine;
use crate::outbox::format_uncertain_reason;
use crate::webhook::types::{
    OutboxTickReport, WebhookAttemptRecord, WebhookOutboxError, WebhookTransport,
    sanitize_error_text,
};
use std::collections::BTreeMap;

pub(in crate::webhook) enum DeliveryOutcome {
    Delivered,
    Retried,
    DeadLettered,
    Uncertain,
}

impl DeliveryOutcome {
    pub(super) fn is_terminal(&self) -> bool {
        !matches!(self, Self::Retried)
    }

    pub(super) fn apply(&self, report: &mut OutboxTickReport) {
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

impl<T: WebhookTransport> DeliveryEngine<'_, T> {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn settle_retry_or_dead(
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
            let delay_ms =
                kxed_utils::time::duration_ms_i64(self.policy.delay_for_attempt(attempt_no));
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
