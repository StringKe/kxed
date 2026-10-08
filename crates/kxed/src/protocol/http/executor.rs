use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// hyper 把每个 HTTP/2 stream 交给 executor 另行 spawn，不在连接 future 里：
/// stream 必须进连接 tracker 并听取取消信号，drain 与 emergency stop 才能收回在途 handler。
#[derive(Clone)]
pub(super) struct TrackedExecutor {
    tracker: TaskTracker,
    cancel: CancellationToken,
    active: Arc<watch::Sender<usize>>,
}

impl TrackedExecutor {
    pub(super) fn new(
        tracker: TaskTracker,
        cancel: CancellationToken,
    ) -> (Self, watch::Receiver<usize>) {
        let (active, idle) = watch::channel(0);
        let executor = Self {
            tracker,
            cancel,
            active: Arc::new(active),
        };
        (executor, idle)
    }
}

impl<F> hyper::rt::Executor<F> for TrackedExecutor
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    fn execute(&self, stream: F) {
        let cancel = self.cancel.clone();
        let active = ActiveStream::new(self.active.clone());
        self.tracker.spawn(async move {
            let _active = active;
            tokio::select! {
                biased;
                () = cancel.cancelled() => {}
                _ = stream => {}
            }
        });
    }
}

/// stream 结束或被取消都要把计数减回去，否则连接永远不会进入空闲。
struct ActiveStream(Arc<watch::Sender<usize>>);

impl ActiveStream {
    fn new(active: Arc<watch::Sender<usize>>) -> Self {
        active.send_modify(|count| *count += 1);
        Self(active)
    }
}

impl Drop for ActiveStream {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// HTTP/2 没有 keep-alive 空闲关闭：在途 stream 归零并持续 `idle` 后返回，由调用方发 GOAWAY。
pub(super) async fn idle_expired(mut active: watch::Receiver<usize>, idle: Duration) {
    loop {
        if active.wait_for(|count| *count == 0).await.is_err() {
            return std::future::pending().await;
        }
        tokio::select! {
            () = tokio::time::sleep(idle) => return,
            changed = active.changed() => {
                if changed.is_err() {
                    return std::future::pending().await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::rt::Executor;

    #[tokio::test(start_paused = true)]
    async fn a_connection_is_idle_only_after_its_streams_end_and_the_window_passes() {
        let tracker = TaskTracker::new();
        let (executor, active) = TrackedExecutor::new(tracker.clone(), CancellationToken::new());
        let (finish, finished) = tokio::sync::oneshot::channel::<()>();
        executor.execute(async move {
            let _ = finished.await;
        });
        let idle = idle_expired(active, Duration::from_secs(60));
        tokio::pin!(idle);
        let busy = tokio::time::timeout(Duration::from_secs(120), &mut idle).await;
        assert!(
            busy.is_err(),
            "an in-flight stream keeps the connection open"
        );
        finish.send(()).unwrap();
        let started = tokio::time::Instant::now();
        idle.await;
        assert!(started.elapsed() >= Duration::from_secs(60));
    }

    #[tokio::test]
    async fn cancellation_ends_streams_inside_the_tracker() {
        let tracker = TaskTracker::new();
        let cancel = CancellationToken::new();
        let (executor, active) = TrackedExecutor::new(tracker.clone(), cancel.clone());
        executor.execute(std::future::pending::<()>());
        assert_eq!(*active.borrow(), 1);
        cancel.cancel();
        tracker.close();
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, tracker.wait())
            .await
            .expect("a cancelled stream leaves the tracker");
        assert_eq!(*active.borrow(), 0);
    }
}
