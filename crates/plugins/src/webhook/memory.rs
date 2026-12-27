//! 内存版 Signed Webhook Outbox 存储，适用于单测与单进程轻量场景。

use super::types::{
    WebhookAttemptRecord, WebhookDeliveryStatus, WebhookOutboxError, WebhookOutboxRecord,
    WebhookOutboxStore,
};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::BTreeMap;

/// 进程内内存 Outbox 存储实现。
#[derive(Debug, Default)]
pub struct MemoryWebhookOutboxStore {
    records: Mutex<BTreeMap<String, WebhookOutboxRecord>>,
}

impl MemoryWebhookOutboxStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回当前全部 Outbox 记录的快照，便于测试与诊断检查。
    pub fn snapshot(&self) -> Vec<WebhookOutboxRecord> {
        self.records.lock().values().cloned().collect()
    }
}

impl WebhookOutboxStore for MemoryWebhookOutboxStore {
    fn is_process_local(&self) -> bool {
        true
    }

    fn enqueue(
        &self,
        record: WebhookOutboxRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        Box::pin(async move {
            let mut guard = self.records.lock();
            if guard.contains_key(&record.id) {
                return Err(WebhookOutboxError::Store(format!(
                    "duplicate webhook outbox id `{}`",
                    record.id
                )));
            }
            guard.insert(record.id.clone(), record);
            Ok(())
        })
    }

    fn claim_due(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<WebhookOutboxRecord>, WebhookOutboxError>> {
        Box::pin(async move {
            let guard = self.records.lock();
            let mut due: Vec<WebhookOutboxRecord> = guard
                .values()
                .filter(|record| {
                    record.status == WebhookDeliveryStatus::Pending
                        && record.next_attempt_at_ms <= now_ms
                })
                .cloned()
                .collect();
            due.sort_by_key(|record| (record.next_attempt_at_ms, record.created_at_ms));
            due.truncate(limit);
            Ok(due)
        })
    }

    fn mark_delivered(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            let mut guard = self.records.lock();
            let record = guard.get_mut(&id).ok_or_else(|| {
                WebhookOutboxError::Store(format!("webhook outbox record `{id}` not found"))
            })?;
            record.status = WebhookDeliveryStatus::Delivered;
            record.attempts = attempt.attempt;
            record.last_status_code = attempt.status_code;
            record.last_error = None;
            record.updated_at_ms = attempt.attempted_at_ms;
            record.attempt_history.push(attempt);
            Ok(())
        })
    }

    fn schedule_retry(
        &self,
        id: &str,
        next_attempt_at_ms: i64,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            let mut guard = self.records.lock();
            let record = guard.get_mut(&id).ok_or_else(|| {
                WebhookOutboxError::Store(format!("webhook outbox record `{id}` not found"))
            })?;
            record.status = WebhookDeliveryStatus::Pending;
            record.attempts = attempt.attempt;
            record.next_attempt_at_ms = next_attempt_at_ms;
            record.last_status_code = attempt.status_code;
            record.last_error = attempt.error.clone();
            record.updated_at_ms = attempt.attempted_at_ms;
            record.attempt_history.push(attempt);
            Ok(())
        })
    }

    fn mark_dead_letter(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            let mut guard = self.records.lock();
            let record = guard.get_mut(&id).ok_or_else(|| {
                WebhookOutboxError::Store(format!("webhook outbox record `{id}` not found"))
            })?;
            record.status = WebhookDeliveryStatus::DeadLetter;
            record.attempts = attempt.attempt;
            record.last_status_code = attempt.status_code;
            record.last_error = attempt.error.clone();
            record.updated_at_ms = attempt.attempted_at_ms;
            record.attempt_history.push(attempt);
            Ok(())
        })
    }

    fn get(
        &self,
        id: &str,
    ) -> BoxFuture<'_, Result<Option<WebhookOutboxRecord>, WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move { Ok(self.records.lock().get(&id).cloned()) })
    }
}
