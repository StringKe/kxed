//! 死信落盘与 `XACK` 准入控制：仅在死信写入返回 `Ok(())` 或策略显式允许放弃时放行确认，防止静默丢数。

use super::{FlushEngine, FlushOutcome, TrackedItem};
use crate::batch_ingest::{DeadLetterKind, DeadLetterPolicy, DeadLetterReason};

const MAX_LOGGED_RECORD_IDS: usize = 8;

impl<T: Clone + Send + 'static> FlushEngine<T> {
    pub(super) async fn dead_letter_tracked(
        &self,
        items: Vec<TrackedItem<T>>,
        kind: DeadLetterKind,
        message: &str,
        attempts: u32,
        outcome: &mut FlushOutcome,
    ) {
        if let Some(dead_letter) = &self.dead_letter {
            for entry in items {
                let mut reason = DeadLetterReason::new(&self.pipeline, kind, message, attempts);
                if let Some(id) = entry.record_id.as_deref() {
                    reason = reason.with_record_id(id);
                }
                match dead_letter.record(&self.ctx, entry.item, reason).await {
                    Ok(()) => {
                        self.counters.record_dead_letter(1);
                        outcome.dead_letter_items += 1;
                        if let Some(id) = entry.record_id {
                            outcome.ackable_ids.push(id);
                        }
                    }
                    Err(dead_letter_error) => {
                        // 死信落盘自身失败时禁止把记录加入 ackable_ids，保留在 Redis PEL 等待接管重试。
                        outcome.unacked_dead_letter_items += 1;
                        tracing::error!(
                            pipeline = %self.pipeline,
                            kind = ?kind,
                            record_index = entry.index,
                            stream_id = entry.record_id.as_deref().unwrap_or("<memory>"),
                            attempts,
                            error = %message,
                            dead_letter_error = %dead_letter_error,
                            "batch ingest dead letter sink failed; leaving record unacknowledged for retry or reclaim"
                        );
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
}
