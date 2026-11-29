//! 有界内存缓冲区的内部状态机与三触发切批决策。

use crate::batch_ingest::metrics::PipelineCounters;
use crate::batch_ingest::{BatchIngestConfig, BatchIngestError, BatchSink};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

pub(super) struct BufferedEntry<T> {
    pub(super) item: T,
    pub(super) bytes: usize,
    pub(super) seq: u64,
    pub(super) enqueued_at: Instant,
}

pub(super) struct BufferState<T> {
    pub(super) queue: VecDeque<BufferedEntry<T>>,
    pub(super) queued_items: usize,
    pub(super) queued_bytes: usize,
    pub(super) in_flight_items: usize,
    pub(super) in_flight_bytes: usize,
    pub(super) draining: bool,
    pub(super) closed: bool,
    pub(super) drain_deadline: Option<Instant>,
    pub(super) next_seq: u64,
    pub(super) flushed_seq: u64,
    pub(super) flush_waiters: Vec<(u64, oneshot::Sender<Result<(), BatchIngestError>>)>,
}

impl<T> BufferState<T> {
    pub(super) fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            queued_items: 0,
            queued_bytes: 0,
            in_flight_items: 0,
            in_flight_bytes: 0,
            draining: false,
            closed: false,
            drain_deadline: None,
            next_seq: 0,
            flushed_seq: 0,
            flush_waiters: Vec::new(),
        }
    }

    pub(super) fn total_items(&self) -> usize {
        self.queued_items + self.in_flight_items
    }

    pub(super) fn total_bytes(&self) -> usize {
        self.queued_bytes + self.in_flight_bytes
    }

    pub(super) fn has_capacity(
        &self,
        items: usize,
        bytes: usize,
        config: &BatchIngestConfig,
    ) -> bool {
        self.total_items().saturating_add(items) <= config.max_buffered_items
            && self.total_bytes().saturating_add(bytes) <= config.max_buffered_bytes
    }

    pub(super) fn resolve_waiters(&mut self) {
        let flushed = self.flushed_seq;
        let mut pending = Vec::new();
        for (target, waiter) in self.flush_waiters.drain(..) {
            if target <= flushed {
                let _ = waiter.send(Ok(()));
            } else {
                pending.push((target, waiter));
            }
        }
        self.flush_waiters = pending;
    }

    pub(super) fn fail_waiters(&mut self, pipeline: &str) {
        for (_, waiter) in self.flush_waiters.drain(..) {
            let _ = waiter.send(Err(BatchIngestError::Closed {
                pipeline: pipeline.to_owned(),
            }));
        }
    }
}

pub(super) enum NextStep<T> {
    Flush {
        items: Vec<T>,
        bytes: usize,
        max_seq: u64,
        drain_deadline: Option<Instant>,
    },
    WaitForData,
    WaitUntil(Instant),
    Exit,
}

/// 按条数、估算字节、最大滞留窗口、显式 `flush` 与 `draining` 状态决定下一步刷批动作。
pub(super) fn decide_next_step<T>(
    state: &mut BufferState<T>,
    config: &BatchIngestConfig,
) -> NextStep<T> {
    if state.queue.is_empty() {
        state.resolve_waiters();
        if state.draining || state.closed {
            state.closed = true;
            return NextStep::Exit;
        }
        return NextStep::WaitForData;
    }

    let now = Instant::now();
    let oldest_deadline = state
        .queue
        .front()
        .map_or(now, |entry| entry.enqueued_at + config.flush_interval);
    let ready = state.draining
        || !state.flush_waiters.is_empty()
        || state.queued_items >= config.max_batch_items
        || state.queued_bytes >= config.max_batch_bytes
        || now >= oldest_deadline;
    if !ready {
        return NextStep::WaitUntil(oldest_deadline);
    }

    let mut items = Vec::with_capacity(state.queued_items.min(config.max_batch_items));
    let mut batch_bytes = 0_usize;
    let mut max_seq = state.flushed_seq;
    while let Some(front) = state.queue.front() {
        if !items.is_empty()
            && (items.len() >= config.max_batch_items
                || batch_bytes.saturating_add(front.bytes) > config.max_batch_bytes)
        {
            break;
        }
        let Some(entry) = state.queue.pop_front() else {
            break;
        };
        batch_bytes += entry.bytes;
        max_seq = max_seq.max(entry.seq);
        items.push(entry.item);
    }
    state.queued_items = state.queued_items.saturating_sub(items.len());
    state.queued_bytes = state.queued_bytes.saturating_sub(batch_bytes);
    state.in_flight_items += items.len();
    state.in_flight_bytes += batch_bytes;
    NextStep::Flush {
        items,
        bytes: batch_bytes,
        max_seq,
        drain_deadline: state.drain_deadline,
    }
}

pub(super) fn measure_items<T: Clone + Send + 'static>(
    pipeline: &str,
    config: &BatchIngestConfig,
    sink: &dyn BatchSink<T>,
    counters: &PipelineCounters,
    items: Vec<T>,
) -> Result<Vec<(T, usize)>, BatchIngestError> {
    let mut total_bytes = 0_usize;
    let mut measured = Vec::with_capacity(items.len());
    for item in items {
        let bytes = sink.estimate_bytes(&item).max(1);
        total_bytes = total_bytes.saturating_add(bytes);
        measured.push((item, bytes));
    }
    if measured.len() > config.max_buffered_items || total_bytes > config.max_buffered_bytes {
        counters.record_enqueue("too_large", measured.len() as u64);
        return Err(BatchIngestError::PayloadTooLarge {
            pipeline: pipeline.to_owned(),
            item_count: measured.len(),
            item_bytes: total_bytes,
            max_buffered_items: config.max_buffered_items,
            max_buffered_bytes: config.max_buffered_bytes,
        });
    }
    Ok(measured)
}

pub(super) fn check_accepting<T>(
    pipeline: &str,
    counters: &PipelineCounters,
    state: &BufferState<T>,
    count: u64,
) -> Result<(), BatchIngestError> {
    if state.draining {
        counters.record_enqueue("draining", count);
        return Err(BatchIngestError::Draining {
            pipeline: pipeline.to_owned(),
        });
    }
    if state.closed {
        counters.record_enqueue("closed", count);
        return Err(BatchIngestError::Closed {
            pipeline: pipeline.to_owned(),
        });
    }
    Ok(())
}

pub(super) fn push_measured<T>(
    config: &BatchIngestConfig,
    counters: &PipelineCounters,
    state: &mut BufferState<T>,
    measured: Vec<(T, usize)>,
) -> bool {
    let was_empty = state.queue.is_empty();
    let now = Instant::now();
    let added_items = measured.len();
    let mut added_bytes = 0_usize;
    for (item, bytes) in measured {
        state.next_seq += 1;
        added_bytes += bytes;
        state.queue.push_back(BufferedEntry {
            item,
            bytes,
            seq: state.next_seq,
            enqueued_at: now,
        });
    }
    state.queued_items += added_items;
    state.queued_bytes += added_bytes;
    counters.set_buffered(state.total_items(), state.total_bytes());
    counters.record_enqueue("accepted", added_items as u64);
    was_empty
        || state.queued_items >= config.max_batch_items
        || state.queued_bytes >= config.max_batch_bytes
}

pub(super) fn effective_wait_deadline(
    caller_deadline: Option<Instant>,
    wait_timeout: Duration,
) -> Instant {
    let fallback = Instant::now() + wait_timeout;
    match caller_deadline {
        Some(deadline) => deadline.min(fallback),
        None => fallback,
    }
}
