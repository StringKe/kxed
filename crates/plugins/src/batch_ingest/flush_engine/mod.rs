//! 刷批重试与二分拆条隔离引擎：复用 `kxed_utils::retry::BackoffPolicy` 处理临时故障，对毒丸批次自动二分隔离坏记录。

mod dead_letter;
#[cfg(test)]
mod dead_letter_tests;
mod partial;

use crate::batch_ingest::metrics::PipelineCounters;
use crate::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchOutcome, BatchSink,
    DeadLetterKind, DeadLetterReason,
};
use kxed_core::AppCtx;
use kxed_utils::retry::{BackoffPolicy, JitterMode, Retryable};
use partial::{record_accepted, split_partial_outcomes};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

/// 携带批次序号与可选持久化记录标识（如 Redis Stream ID）的待刷盘条目。
pub(crate) struct TrackedItem<T> {
    pub(crate) index: usize,
    pub(crate) record_id: Option<String>,
    pub(crate) item: T,
}

/// 死信接收器写入失败后待退避重试的记录及其原始死信上下文。
pub(crate) struct PendingDeadLetter<T> {
    pub(crate) index: usize,
    pub(crate) record_id: Option<String>,
    pub(crate) item: T,
    pub(crate) reason: DeadLetterReason,
}

/// 单批刷盘执行汇总。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FlushOutcome {
    pub(crate) flushed_items: usize,
    pub(crate) dead_letter_items: usize,
    pub(crate) unacked_dead_letter_items: usize,
    pub(crate) split_count: usize,
    pub(crate) ackable_ids: Vec<String>,
}

enum SubBatchResult<T> {
    Ok(Vec<TrackedItem<T>>),
    Poisoned {
        items: Vec<TrackedItem<T>>,
        message: String,
        attempts: u32,
    },
    RetriesExhausted {
        items: Vec<TrackedItem<T>>,
        message: String,
        attempts: u32,
    },
    Fatal {
        items: Vec<TrackedItem<T>>,
        message: String,
        attempts: u32,
    },
}

/// 负责将一批记录安全落盘：遇 `Retryable` 按指数退避重试，遇 `Poisoned` 或重试耗尽按配置二分拆条并送死信。
pub(crate) struct FlushEngine<T: Clone + Send + 'static> {
    pipeline: String,
    sink: Arc<dyn BatchSink<T>>,
    dead_letter: Option<Arc<dyn BatchDeadLetterSink<T>>>,
    counters: Arc<PipelineCounters>,
    config: BatchIngestConfig,
    ctx: AppCtx,
    jitter_state: AtomicU64,
}

impl<T: Clone + Send + 'static> FlushEngine<T> {
    pub(crate) fn new(
        pipeline: String,
        sink: Arc<dyn BatchSink<T>>,
        dead_letter: Option<Arc<dyn BatchDeadLetterSink<T>>>,
        counters: Arc<PipelineCounters>,
        config: BatchIngestConfig,
        ctx: AppCtx,
    ) -> Self {
        let seed = (std::process::id() as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(1);
        Self {
            pipeline,
            sink,
            dead_letter,
            counters,
            config,
            ctx,
            jitter_state: AtomicU64::new(seed),
        }
    }

    #[cfg(any(test, feature = "batch-ingest-redis"))]
    pub(crate) async fn flush_tracked(
        &self,
        batch: Vec<TrackedItem<T>>,
        drain_deadline: Option<Instant>,
    ) -> FlushOutcome {
        self.flush_tracked_detailed(batch, drain_deadline).await.0
    }

    pub(crate) async fn flush_tracked_detailed(
        &self,
        batch: Vec<TrackedItem<T>>,
        drain_deadline: Option<Instant>,
    ) -> (FlushOutcome, Vec<PendingDeadLetter<T>>) {
        let mut outcome = FlushOutcome::default();
        let mut failed_dead_letters = Vec::new();
        if batch.is_empty() {
            return (outcome, failed_dead_letters);
        }
        let mut stack: Vec<(Vec<TrackedItem<T>>, bool)> = vec![(batch, false)];
        while let Some((items, split_probe)) = stack.pop() {
            if items.is_empty() {
                continue;
            }
            let max_retries = if split_probe {
                0
            } else {
                self.config.max_retries
            };
            match self
                .flush_sub_batch(
                    items,
                    max_retries,
                    drain_deadline,
                    &mut outcome,
                    &mut failed_dead_letters,
                )
                .await
            {
                SubBatchResult::Ok(flushed) => record_accepted(flushed, &mut outcome),
                SubBatchResult::Poisoned {
                    mut items,
                    message,
                    attempts,
                } => {
                    if self.config.isolate_poisoned && items.len() > 1 {
                        let total = items.len();
                        let right = items.split_off(total / 2);
                        outcome.split_count += 1;
                        tracing::warn!(
                            pipeline = %self.pipeline,
                            batch_items = total,
                            error = %message,
                            "splitting poisoned batch to isolate bad records"
                        );
                        stack.push((right, false));
                        stack.push((items, false));
                    } else {
                        self.dead_letter_tracked(
                            items,
                            DeadLetterKind::Poisoned,
                            &message,
                            attempts,
                            &mut outcome,
                            &mut failed_dead_letters,
                        )
                        .await;
                    }
                }
                SubBatchResult::RetriesExhausted {
                    mut items,
                    message,
                    attempts,
                } => {
                    if self.config.isolate_poisoned && items.len() > 1 {
                        let total = items.len();
                        let right = items.split_off(total / 2);
                        outcome.split_count += 1;
                        tracing::warn!(
                            pipeline = %self.pipeline,
                            batch_items = total,
                            error = %message,
                            "splitting batch after retry exhaustion to isolate failing records"
                        );
                        stack.push((right, true));
                        stack.push((items, true));
                    } else {
                        self.dead_letter_tracked(
                            items,
                            DeadLetterKind::RetriesExhausted,
                            &message,
                            attempts,
                            &mut outcome,
                            &mut failed_dead_letters,
                        )
                        .await;
                    }
                }
                SubBatchResult::Fatal {
                    items,
                    message,
                    attempts,
                } => {
                    self.dead_letter_tracked(
                        items,
                        DeadLetterKind::Fatal,
                        &message,
                        attempts,
                        &mut outcome,
                        &mut failed_dead_letters,
                    )
                    .await;
                }
            }
        }
        (outcome, failed_dead_letters)
    }

    async fn flush_sub_batch(
        &self,
        mut items: Vec<TrackedItem<T>>,
        max_retries: u32,
        drain_deadline: Option<Instant>,
        outcome: &mut FlushOutcome,
        failed_dead_letters: &mut Vec<PendingDeadLetter<T>>,
    ) -> SubBatchResult<T> {
        let backoff = BackoffPolicy::new(self.config.initial_backoff, self.config.max_backoff)
            .with_jitter(JitterMode::Equal);
        let mut attempt = 0_u32;
        loop {
            let raw_items: Vec<T> = items.iter().map(|entry| entry.item.clone()).collect();
            let started = Instant::now();
            let result = self.sink.flush_with_outcome(&self.ctx, raw_items).await;
            let elapsed = started.elapsed();
            match result {
                Ok(BatchOutcome::AllAccepted) => {
                    let count = items.len();
                    self.counters
                        .record_flush_outcome("ok", elapsed, count as u64);
                    return SubBatchResult::Ok(items);
                }
                Ok(BatchOutcome::Partial(per_item)) => {
                    let split = split_partial_outcomes(items, per_item);
                    if !split.accepted.is_empty() {
                        let count = split.accepted.len() as u64;
                        self.counters.record_flush_outcome("ok", elapsed, count);
                        record_accepted(split.accepted, outcome);
                    }
                    for (entry, message) in split.rejected {
                        self.dead_letter_tracked(
                            vec![entry],
                            DeadLetterKind::Poisoned,
                            &message,
                            attempt + 1,
                            outcome,
                            failed_dead_letters,
                        )
                        .await;
                    }
                    if split.retryable.is_empty() {
                        return SubBatchResult::Ok(Vec::new());
                    }
                    items = split.retryable;
                    let message = split
                        .retry_message
                        .unwrap_or_else(|| "partial batch retryable failure".to_owned());
                    let delay = backoff.delay_for_attempt(attempt, self.next_unit_random());
                    let next_delay = clamp_delay_for_drain(delay, drain_deadline);
                    if attempt < max_retries && next_delay.is_some() {
                        let wait = next_delay.unwrap_or(Duration::ZERO);
                        self.counters.record_flush_outcome("retry", elapsed, 0);
                        if !wait.is_zero() {
                            tokio::time::sleep(wait).await;
                        }
                        attempt += 1;
                        continue;
                    }
                    self.counters.record_flush_outcome("exhausted", elapsed, 0);
                    return SubBatchResult::RetriesExhausted {
                        items,
                        message,
                        attempts: attempt + 1,
                    };
                }
                Err(BatchFlushError::Poisoned { message }) => {
                    self.counters.record_flush_outcome("poisoned", elapsed, 0);
                    return SubBatchResult::Poisoned {
                        items,
                        message,
                        attempts: attempt + 1,
                    };
                }
                Err(BatchFlushError::Fatal { message }) => {
                    self.counters.record_flush_outcome("fatal", elapsed, 0);
                    return SubBatchResult::Fatal {
                        items,
                        message,
                        attempts: attempt + 1,
                    };
                }
                Err(error @ BatchFlushError::Retryable { .. }) => {
                    let delay = error
                        .retry_after()
                        .map(|hint| hint.min(self.config.max_backoff))
                        .unwrap_or_else(|| {
                            backoff.delay_for_attempt(attempt, self.next_unit_random())
                        });
                    let message = error.message().to_owned();
                    let next_delay = clamp_delay_for_drain(delay, drain_deadline);
                    if attempt < max_retries && next_delay.is_some() {
                        let wait = next_delay.unwrap_or(Duration::ZERO);
                        self.counters.record_flush_outcome("retry", elapsed, 0);
                        tracing::warn!(
                            pipeline = %self.pipeline,
                            attempt = attempt + 1,
                            max_retries,
                            delay_ms = wait.as_millis() as u64,
                            error = %message,
                            "retrying batch ingest flush"
                        );
                        if !wait.is_zero() {
                            tokio::time::sleep(wait).await;
                        }
                        attempt += 1;
                        continue;
                    }
                    self.counters.record_flush_outcome("exhausted", elapsed, 0);
                    return SubBatchResult::RetriesExhausted {
                        items,
                        message,
                        attempts: attempt + 1,
                    };
                }
            }
        }
    }
}

fn clamp_delay_for_drain(delay: Duration, drain_deadline: Option<Instant>) -> Option<Duration> {
    let Some(deadline) = drain_deadline else {
        return Some(delay);
    };
    let remaining = deadline.checked_duration_since(Instant::now())?;
    if remaining.is_zero() {
        return None;
    }
    Some(delay.min(remaining))
}
