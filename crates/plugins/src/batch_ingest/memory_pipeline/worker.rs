//! 进程内内存攒批后台刷批协程：监听三触发条件并在刷盘完成后释放背压水位与通知等待方。

use super::MemoryInner;
use super::state::{NextStep, RetryDeadLetterEntry, decide_next_step};
use crate::batch_ingest::DeadLetterPolicy;
use crate::batch_ingest::flush_engine::{FlushEngine, PendingDeadLetter, TrackedItem};
use std::sync::Arc;
use std::time::Instant;

pub(super) async fn run_memory_worker<T: Clone + Send + 'static>(
    inner: Arc<MemoryInner<T>>,
    engine: FlushEngine<T>,
) {
    loop {
        let notified = inner.has_data.notified();
        tokio::pin!(notified);
        let step = {
            let mut state = inner.state.lock();
            match decide_next_step(&mut state, &inner.config) {
                NextStep::WaitForData => {
                    notified.as_mut().enable();
                    NextStep::WaitForData
                }
                NextStep::WaitUntil(deadline) => {
                    notified.as_mut().enable();
                    NextStep::WaitUntil(deadline)
                }
                other => other,
            }
        };

        match step {
            NextStep::Exit => return,
            NextStep::WaitForData => notified.await,
            NextStep::WaitUntil(deadline) => {
                tokio::select! {
                    () = notified => {}
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {}
                }
            }
            NextStep::Flush {
                entries,
                bytes,
                max_seq,
                drain_deadline,
            } => {
                let count = entries.len();
                let meta: Vec<(u64, usize)> = entries
                    .iter()
                    .map(|entry| (entry.seq, entry.bytes))
                    .collect();
                let tracked: Vec<TrackedItem<T>> = entries
                    .into_iter()
                    .enumerate()
                    .map(|(index, entry)| TrackedItem {
                        index,
                        record_id: None,
                        item: entry.item,
                    })
                    .collect();
                let (_outcome, failed_dead_letters) =
                    engine.flush_tracked_detailed(tracked, drain_deadline).await;
                let retain_dead_letters =
                    inner.config.dead_letter_policy == DeadLetterPolicy::RequireSink;
                {
                    let mut state = inner.state.lock();
                    state.in_flight_items = state.in_flight_items.saturating_sub(count);
                    state.in_flight_bytes = state.in_flight_bytes.saturating_sub(bytes);
                    state.in_flight_seqs.clear();
                    if retain_dead_letters {
                        for failed in failed_dead_letters {
                            let (seq, item_bytes) =
                                meta.get(failed.index).copied().unwrap_or((0, 1));
                            let delay = engine.dead_letter_backoff_delay(0);
                            state.dead_letter_items += 1;
                            state.dead_letter_bytes += item_bytes;
                            state.dead_letter_queue.push_back(RetryDeadLetterEntry {
                                item: failed.item,
                                bytes: item_bytes,
                                seq,
                                reason: failed.reason,
                                retry_attempt: 0,
                                next_retry_at: Instant::now() + delay,
                            });
                        }
                    }
                    state.flushed_seq = state.flushed_seq.max(max_seq);
                    inner
                        .counters
                        .set_buffered(state.total_items(), state.total_bytes());
                    state.resolve_waiters();
                }
                inner.has_space.notify_waiters();
            }
            NextStep::RetryDeadLetters { entries, bytes } => {
                let count = entries.len();
                let mut still_failed = Vec::new();
                for entry in entries {
                    let next_attempt = entry.retry_attempt.saturating_add(1);
                    let pending = PendingDeadLetter {
                        index: 0,
                        record_id: None,
                        item: entry.item,
                        reason: entry.reason,
                    };
                    if let Err(failed) = engine.retry_dead_letter(pending, next_attempt).await {
                        let delay = engine.dead_letter_backoff_delay(next_attempt);
                        still_failed.push(RetryDeadLetterEntry {
                            item: failed.item,
                            bytes: entry.bytes,
                            seq: entry.seq,
                            reason: failed.reason,
                            retry_attempt: next_attempt,
                            next_retry_at: Instant::now() + delay,
                        });
                    }
                }
                {
                    let mut state = inner.state.lock();
                    state.in_flight_items = state.in_flight_items.saturating_sub(count);
                    state.in_flight_bytes = state.in_flight_bytes.saturating_sub(bytes);
                    state.in_flight_seqs.clear();
                    for failed in still_failed {
                        state.dead_letter_items += 1;
                        state.dead_letter_bytes += failed.bytes;
                        state.dead_letter_queue.push_back(failed);
                    }
                    inner
                        .counters
                        .set_buffered(state.total_items(), state.total_bytes());
                    state.resolve_waiters();
                }
                inner.has_space.notify_waiters();
            }
        }
    }
}
