//! 刷批重试与二分拆条隔离引擎：复用 `kxed_utils::retry::BackoffPolicy` 处理临时故障，对毒丸批次自动二分隔离坏记录。

use crate::batch_ingest::metrics::PipelineCounters;
use crate::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchIngestConfig, BatchSink, DeadLetterKind,
    DeadLetterReason,
};
use kxed_core::AppCtx;
use kxed_utils::retry::{BackoffPolicy, JitterMode, Retryable};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 单批刷盘执行汇总。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FlushOutcome {
    pub(crate) flushed_items: usize,
    pub(crate) dead_letter_items: usize,
    pub(crate) split_count: usize,
}

enum SubBatchResult<T> {
    Ok(usize),
    Poisoned {
        items: Vec<T>,
        message: String,
        attempts: u32,
    },
    RetriesExhausted {
        items: Vec<T>,
        message: String,
        attempts: u32,
    },
    Fatal {
        items: Vec<T>,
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

    pub(crate) async fn flush_batch(
        &self,
        batch: Vec<T>,
        drain_deadline: Option<Instant>,
    ) -> FlushOutcome {
        let mut outcome = FlushOutcome::default();
        if batch.is_empty() {
            return outcome;
        }
        let mut stack: Vec<(Vec<T>, bool)> = vec![(batch, false)];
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
                .flush_sub_batch(items, max_retries, drain_deadline)
                .await
            {
                SubBatchResult::Ok(count) => {
                    outcome.flushed_items += count;
                }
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
                        outcome.dead_letter_items += items.len();
                        self.dead_letter_all(items, DeadLetterKind::Poisoned, &message, attempts)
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
                        outcome.dead_letter_items += items.len();
                        self.dead_letter_all(
                            items,
                            DeadLetterKind::RetriesExhausted,
                            &message,
                            attempts,
                        )
                        .await;
                    }
                }
                SubBatchResult::Fatal {
                    items,
                    message,
                    attempts,
                } => {
                    outcome.dead_letter_items += items.len();
                    self.dead_letter_all(items, DeadLetterKind::Fatal, &message, attempts)
                        .await;
                }
            }
        }
        outcome
    }

    async fn flush_sub_batch(
        &self,
        items: Vec<T>,
        max_retries: u32,
        drain_deadline: Option<Instant>,
    ) -> SubBatchResult<T> {
        let backoff = BackoffPolicy::new(self.config.initial_backoff, self.config.max_backoff)
            .with_jitter(JitterMode::Equal);
        let mut attempt = 0_u32;
        loop {
            let started = Instant::now();
            let result = self.sink.flush(&self.ctx, items.clone()).await;
            let elapsed = started.elapsed();
            match result {
                Ok(()) => {
                    let count = items.len();
                    self.counters
                        .record_flush_outcome("ok", elapsed, count as u64);
                    return SubBatchResult::Ok(count);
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

    async fn dead_letter_all(
        &self,
        items: Vec<T>,
        kind: DeadLetterKind,
        message: &str,
        attempts: u32,
    ) {
        self.counters.record_dead_letter(items.len() as u64);
        if let Some(dead_letter) = &self.dead_letter {
            for item in items {
                let reason = DeadLetterReason::new(&self.pipeline, kind, message, attempts);
                dead_letter.record(&self.ctx, item, reason).await;
            }
        } else {
            tracing::error!(
                pipeline = %self.pipeline,
                kind = ?kind,
                count = items.len(),
                attempts,
                error = %message,
                "batch ingest records routed to dead letter without a BatchDeadLetterSink"
            );
        }
    }

    fn next_unit_random(&self) -> f64 {
        let mut value = self
            .jitter_state
            .fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^= value >> 31;
        ((value >> 11) as f64) / ((1_u64 << 53) as f64)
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
