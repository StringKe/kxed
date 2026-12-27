use crate::web_ssr::error::WebSsrError;
use futures_util::future::BoxFuture;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use tokio::sync::{Semaphore, mpsc, oneshot};

const LARGE_STACK_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_QUEUE_CAPACITY: usize = 64;
const DEFAULT_MAX_CONCURRENT_TASKS: usize = 16;
type BoxedTask = BoxFuture<'static, ()>;

struct DispatchFuture {
    dispatch: tracing::Dispatch,
    inner: BoxedTask,
}

impl Future for DispatchFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.as_mut().get_mut();
        tracing::dispatcher::with_default(&this.dispatch, || this.inner.as_mut().poll(cx))
    }
}

/// 托管在 8 MiB 栈专用线程上的单线程 Tokio 运行时，避免 debug 构建下
/// QuickJS-NG 在默认 2 MiB tokio worker 线程上发生原生栈溢出。
pub(crate) struct LargeStackExecutor {
    task_tx: Option<mpsc::Sender<BoxedTask>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl LargeStackExecutor {
    pub(crate) fn new() -> Result<Self, WebSsrError> {
        Self::with_limits(DEFAULT_QUEUE_CAPACITY, DEFAULT_MAX_CONCURRENT_TASKS)
    }

    pub(crate) fn with_limits(
        queue_capacity: usize,
        max_concurrent_tasks: usize,
    ) -> Result<Self, WebSsrError> {
        if queue_capacity == 0 || max_concurrent_tasks == 0 {
            return Err(WebSsrError::Runtime(
                "kxed-ssr-stack queue_capacity and max_concurrent_tasks must be >= 1".to_owned(),
            ));
        }

        let (task_tx, mut task_rx) = mpsc::channel::<BoxedTask>(queue_capacity);
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let thread = std::thread::Builder::new()
            .name("kxed-ssr-stack".into())
            .stack_size(LARGE_STACK_BYTES)
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => {
                        let _ = ready_tx.send(Ok(()));
                        rt
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err.to_string()));
                        return;
                    }
                };
                let permits = Arc::new(Semaphore::new(max_concurrent_tasks));
                rt.block_on(async move {
                    loop {
                        let permit = tokio::select! {
                            biased;
                            _ = &mut shutdown_rx => break,
                            acquired = Arc::clone(&permits).acquire_owned() => match acquired {
                                Ok(permit) => permit,
                                Err(_) => break,
                            }
                        };
                        let maybe_task = tokio::select! {
                            biased;
                            _ = &mut shutdown_rx => break,
                            task = task_rx.recv() => task,
                        };
                        match maybe_task {
                            Some(task) => {
                                tokio::spawn(async move {
                                    let _permit = permit;
                                    task.await;
                                });
                            }
                            None => break,
                        }
                    }
                });
            })
            .map_err(|err| WebSsrError::Runtime(format!("spawn kxed-ssr-stack failed: {err}")))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                task_tx: Some(task_tx),
                shutdown_tx: Some(shutdown_tx),
                thread: Some(thread),
            }),
            Ok(Err(msg)) => Err(WebSsrError::Runtime(format!(
                "kxed-ssr-stack init failed: {msg}"
            ))),
            Err(_) => Err(WebSsrError::Runtime(
                "kxed-ssr-stack exited early".to_owned(),
            )),
        }
    }

    pub(crate) async fn run<F, T>(&self, fut: F) -> Result<T, WebSsrError>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        let (res_tx, res_rx) = oneshot::channel();
        let tx = self
            .task_tx
            .as_ref()
            .ok_or_else(|| WebSsrError::Runtime("kxed-ssr-stack executor closed".to_owned()))?;
        let task = DispatchFuture {
            dispatch,
            inner: Box::pin(async move {
                let _ = res_tx.send(fut.await);
            }),
        };
        tx.try_send(Box::pin(task)).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => WebSsrError::Busy,
            mpsc::error::TrySendError::Closed(_) => {
                WebSsrError::Runtime("kxed-ssr-stack executor closed".to_owned())
            }
        })?;
        res_rx
            .await
            .map_err(|_| WebSsrError::Runtime("kxed-ssr-stack task dropped".to_owned()))
    }
}

impl Drop for LargeStackExecutor {
    fn drop(&mut self) {
        self.task_tx.take();
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;

    #[test]
    fn with_limits_rejects_zero_capacity_or_concurrency() {
        assert!(matches!(
            LargeStackExecutor::with_limits(0, 1),
            Err(WebSsrError::Runtime(_))
        ));
        assert!(matches!(
            LargeStackExecutor::with_limits(1, 0),
            Err(WebSsrError::Runtime(_))
        ));
    }

    #[tokio::test]
    async fn bounded_queue_and_concurrency_return_busy_when_saturated_and_recover() {
        let exec = Arc::new(LargeStackExecutor::with_limits(1, 1).expect("executor"));
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());

        let started_task = Arc::clone(&started);
        let release_task = Arc::clone(&release);
        let first = tokio::spawn({
            let exec = Arc::clone(&exec);
            async move {
                exec.run(async move {
                    started_task.notify_one();
                    release_task.notified().await;
                    1usize
                })
                .await
            }
        });
        started.notified().await;

        let second = exec.run(async { 2usize });
        tokio::pin!(second);
        assert!(
            futures_util::poll!(&mut second).is_pending(),
            "second task should occupy the single bounded queue slot"
        );

        let third = exec.run(async { 3usize }).await;
        assert!(
            matches!(third, Err(WebSsrError::Busy)),
            "third task must fail fast with Busy when queue is full, got {third:?}"
        );

        release.notify_one();
        assert_eq!(first.await.unwrap().unwrap(), 1);
        assert_eq!(second.await.unwrap(), 2);
        assert_eq!(exec.run(async { 4usize }).await.unwrap(), 4);
    }

    #[tokio::test]
    async fn semaphore_caps_in_flight_concurrent_tasks() {
        let exec = Arc::new(LargeStackExecutor::with_limits(8, 2).expect("executor"));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for index in 0..6usize {
            let exec = Arc::clone(&exec);
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            handles.push(tokio::spawn(async move {
                exec.run(async move {
                    let now = active.fetch_add(1, Ordering::AcqRel) + 1;
                    peak.fetch_max(now, Ordering::AcqRel);
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                    active.fetch_sub(1, Ordering::AcqRel);
                    index
                })
                .await
            }));
        }

        for (expected, handle) in handles.into_iter().enumerate() {
            assert_eq!(handle.await.unwrap().unwrap(), expected);
        }
        assert!(
            peak.load(Ordering::Acquire) <= 2,
            "peak concurrency exceeded limit: {}",
            peak.load(Ordering::Acquire)
        );
    }
}
