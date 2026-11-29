//! 进程内内存攒批后台刷批协程：监听三触发条件并在刷盘完成后释放背压水位与通知等待方。

use super::state::{decide_next_step, NextStep};
use super::MemoryInner;
use crate::batch_ingest::flush_engine::FlushEngine;
use std::sync::Arc;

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
                items,
                bytes,
                max_seq,
                drain_deadline,
            } => {
                let count = items.len();
                let _ = engine.flush_batch(items, drain_deadline).await;
                {
                    let mut state = inner.state.lock();
                    state.in_flight_items = state.in_flight_items.saturating_sub(count);
                    state.in_flight_bytes = state.in_flight_bytes.saturating_sub(bytes);
                    state.flushed_seq = state.flushed_seq.max(max_seq);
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
