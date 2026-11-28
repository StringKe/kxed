use super::GraphExecution;
use crate::task::capacity::ByteLease;
use crate::task::TaskFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::time::Duration;

pub(super) struct ChildHints {
    pending: FuturesUnordered<TaskFuture<'static, ()>>,
    _memory: ByteLease,
}

impl ChildHints {
    pub(super) fn subscribe(root: &GraphExecution, emitted: u32) -> Option<Self> {
        // 订阅、watch channel 和待唤醒 future 共享图预算，满载时仍由原轮询推进。
        let bytes = (emitted as usize).checked_mul(1024)?;
        let memory = root.shared.graph_bytes_pool.try_acquire(bytes)?;
        let pending = (0..emitted)
            .map(|ordinal| {
                let mut reader = root.signals.subscribe(root.child_id(ordinal));
                Box::pin(async move { reader.changed().await }) as TaskFuture<'static, ()>
            })
            .collect();
        Some(Self {
            pending,
            _memory: memory,
        })
    }

    pub(super) async fn wait(&mut self, remaining: u32, interval: Duration) {
        let poll = tokio::time::sleep(interval);
        tokio::pin!(poll);
        for _ in 0..remaining {
            tokio::select! {
                () = &mut poll => return,
                _ = self.pending.next(), if !self.pending.is_empty() => {},
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::capacity::BytePool;
    use tokio::sync::oneshot;

    #[tokio::test(start_paused = true)]
    async fn partial_and_missing_hints_keep_the_original_poll_deadline() {
        let pool = BytePool::new(1024);
        let (ready, received) = oneshot::channel();
        let pending = FuturesUnordered::<TaskFuture<'static, ()>>::new();
        pending.push(Box::pin(async move { received.await.unwrap() }));
        let mut hints = ChildHints {
            pending,
            _memory: pool.try_acquire(1024).unwrap(),
        };
        let start = tokio::time::Instant::now();
        ready.send(()).unwrap();
        hints.wait(2, Duration::from_secs(5)).await;
        assert_eq!(start.elapsed(), Duration::from_secs(5));
        hints.wait(1, Duration::from_secs(5)).await;
        assert_eq!(start.elapsed(), Duration::from_secs(10));
        drop(hints);
        assert!(pool.try_acquire(1024).is_some());
    }
}
