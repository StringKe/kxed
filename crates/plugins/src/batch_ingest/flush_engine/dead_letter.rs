//! 死信落盘与 `XACK` 准入控制：仅在死信写入返回 `Ok(())` 或策略显式允许放弃时放行确认，防止静默丢数。

use super::{FlushEngine, FlushOutcome, PendingDeadLetter, TrackedItem};
use crate::batch_ingest::{DeadLetterKind, DeadLetterPolicy, DeadLetterReason};
use kxed_utils::retry::{BackoffPolicy, JitterMode};
use std::sync::atomic::Ordering;
use std::time::Duration;

const MAX_LOGGED_RECORD_IDS: usize = 8;

impl<T: Clone + Send + 'static> FlushEngine<T> {
    pub(super) async fn dead_letter_tracked(
        &self,
        items: Vec<TrackedItem<T>>,
        kind: DeadLetterKind,
        message: &str,
        attempts: u32,
        outcome: &mut FlushOutcome,
        failed_dead_letters: &mut Vec<PendingDeadLetter<T>>,
    ) {
        if let Some(dead_letter) = &self.dead_letter {
            for entry in items {
                let mut reason = DeadLetterReason::new(&self.pipeline, kind, message, attempts);
                if let Some(id) = entry.record_id.as_deref() {
                    reason = reason.with_record_id(id);
                }
                match dead_letter
                    .record(&self.ctx, entry.item.clone(), reason.clone())
                    .await
                {
                    Ok(()) => {
                        self.counters.record_dead_letter(1);
                        outcome.dead_letter_items += 1;
                        if let Some(id) = entry.record_id {
                            outcome.ackable_ids.push(id);
                        }
                    }
                    Err(dead_letter_error) => {
                        outcome.unacked_dead_letter_items += 1;
                        self.log_dead_letter_failure(
                            &entry.record_id,
                            entry.index,
                            &reason,
                            &dead_letter_error,
                            0,
                        );
                        failed_dead_letters.push(PendingDeadLetter {
                            index: entry.index,
                            record_id: entry.record_id,
                            item: entry.item,
                            reason,
                        });
                    }
                }
            }
            return;
        }

        let count = items.len();
        let first_record_index = items.first().map(|entry| entry.index);
        let stream_ids: Vec<&str> = items
            .iter()
            .filter_map(|entry| entry.record_id.as_deref())
            .take(MAX_LOGGED_RECORD_IDS)
            .collect();

        match self.config.dead_letter_policy {
            DeadLetterPolicy::LogAndDrop => {
                self.counters.record_dead_letter(count as u64);
                outcome.dead_letter_items += count;
                tracing::error!(
                    pipeline = %self.pipeline,
                    kind = ?kind,
                    count,
                    first_record_index = ?first_record_index,
                    stream_ids = ?stream_ids,
                    attempts,
                    error = %message,
                    "batch ingest dropped unrecoverable records without a BatchDeadLetterSink; configure BatchPipelineSpec::with_dead_letter or set batch_ingest.dead_letter_policy = \"require_sink\""
                );
                for entry in items {
                    if let Some(id) = entry.record_id {
                        outcome.ackable_ids.push(id);
                    }
                }
            }
            DeadLetterPolicy::RequireSink => {
                // 未配置死信接收器且开启防丢策略时拒绝放行确认，阻止持久化后端静默丢弃不可恢复记录。
                outcome.unacked_dead_letter_items += count;
                tracing::error!(
                    pipeline = %self.pipeline,
                    kind = ?kind,
                    count,
                    first_record_index = ?first_record_index,
                    stream_ids = ?stream_ids,
                    attempts,
                    error = %message,
                    "batch ingest refused to drop unrecoverable records without a BatchDeadLetterSink (dead_letter_policy = require_sink); leaving records unacknowledged; configure BatchPipelineSpec::with_dead_letter"
                );
            }
        }
    }

    /// 计算死信重试的有界退避延迟（受 `initial_backoff..=max_backoff` 约束）。
    pub(crate) fn dead_letter_backoff_delay(&self, attempt: u32) -> Duration {
        BackoffPolicy::new(self.config.initial_backoff, self.config.max_backoff)
            .with_jitter(JitterMode::Equal)
            .delay_for_attempt(attempt, self.next_unit_random())
    }

    pub(super) fn next_unit_random(&self) -> f64 {
        let mut value = self
            .jitter_state
            .fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^= value >> 31;
        ((value >> 11) as f64) / ((1_u64 << 53) as f64)
    }

    /// 仅重试死信接收器写入，不再触发主写入 [`crate::batch_ingest::BatchSink`]。
    pub(crate) async fn retry_dead_letter(
        &self,
        entry: PendingDeadLetter<T>,
        retry_attempt: u32,
    ) -> Result<Option<String>, PendingDeadLetter<T>> {
        let Some(dead_letter) = &self.dead_letter else {
            return Err(entry);
        };
        match dead_letter
            .record(&self.ctx, entry.item.clone(), entry.reason.clone())
            .await
        {
            Ok(()) => {
                self.counters.record_dead_letter(1);
                Ok(entry.record_id)
            }
            Err(dead_letter_error) => {
                self.log_dead_letter_failure(
                    &entry.record_id,
                    entry.index,
                    &entry.reason,
                    &dead_letter_error,
                    retry_attempt,
                );
                Err(entry)
            }
        }
    }

    fn log_dead_letter_failure(
        &self,
        record_id: &Option<String>,
        record_index: usize,
        reason: &DeadLetterReason,
        dead_letter_error: &str,
        retry_attempt: u32,
    ) {
        if let Some(id) = record_id.as_deref() {
            tracing::error!(
                pipeline = %self.pipeline,
                kind = ?reason.kind,
                record_index,
                stream_id = id,
                attempts = reason.attempts,
                retry_attempt,
                error = %reason.message,
                dead_letter_error = %dead_letter_error,
                "batch ingest dead letter sink failed; leaving persisted record unsettled for dead-letter retry or recovery"
            );
            return;
        }

        match self.config.dead_letter_policy {
            DeadLetterPolicy::RequireSink => {
                tracing::error!(
                    pipeline = %self.pipeline,
                    kind = ?reason.kind,
                    record_index,
                    attempts = reason.attempts,
                    retry_attempt,
                    error = %reason.message,
                    dead_letter_error = %dead_letter_error,
                    "batch ingest dead letter sink failed on memory pipeline (require_sink); retaining record in memory for dead-letter retry (memory buffer is not preserved after process exit)"
                );
            }
            DeadLetterPolicy::LogAndDrop => {
                tracing::error!(
                    pipeline = %self.pipeline,
                    kind = ?reason.kind,
                    record_index,
                    attempts = reason.attempts,
                    error = %reason.message,
                    dead_letter_error = %dead_letter_error,
                    "batch ingest dead letter sink failed on memory pipeline (log_and_drop); record dropped (memory buffer is not preserved after process exit)"
                );
            }
        }
    }
}
