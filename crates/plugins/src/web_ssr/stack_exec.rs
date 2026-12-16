use crate::web_ssr::error::WebSsrError;
use futures_util::future::BoxFuture;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use tokio::sync::{mpsc, oneshot};

const LARGE_STACK_BYTES: usize = 8 * 1024 * 1024;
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
    task_tx: Option<mpsc::UnboundedSender<BoxedTask>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    _thread: Option<JoinHandle<()>>,
}

impl LargeStackExecutor {
    pub(crate) fn new() -> Result<Self, WebSsrError> {
        let (task_tx, mut task_rx) = mpsc::unbounded_channel::<BoxedTask>();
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
                rt.block_on(async move {
                    loop {
                        tokio::select! {
                            biased;
                            _ = &mut shutdown_rx => break,
                            maybe_task = task_rx.recv() => match maybe_task {
                                Some(task) => { tokio::spawn(task); }
                                None => break,
                            }
                        }
                    }
                });
            })
            .map_err(|err| WebSsrError::Runtime(format!("spawn kxed-ssr-stack failed: {err}")))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                task_tx: Some(task_tx),
                shutdown_tx: Some(shutdown_tx),
                _thread: Some(thread),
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
        tx.send(Box::pin(task))
            .map_err(|_| WebSsrError::Runtime("kxed-ssr-stack executor closed".to_owned()))?;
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
    }
}
