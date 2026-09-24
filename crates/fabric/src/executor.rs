use futures_util::FutureExt;
use std::future::Future;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

#[derive(Default)]
pub(crate) struct AskExecutor {
    tasks: TaskTracker,
    stop: CancellationToken,
}

impl AskExecutor {
    // 调用方先持有 handler permit，执行任务数才与现有准入容量相同。
    pub(crate) fn spawn(
        &self,
        future: impl Future<Output = ()> + Send + 'static,
        on_panic: impl FnOnce() + Send + 'static,
    ) {
        let stop = self.stop.clone();
        self.tasks.spawn(async move {
            tokio::select! {
                biased;
                () = stop.cancelled() => {}
                result = std::panic::AssertUnwindSafe(future).catch_unwind() => {
                    if result.is_err() {
                        on_panic();
                    }
                }
            }
        });
    }

    pub(crate) fn close(&self) {
        self.stop.cancel();
        self.tasks.close();
    }

    // 必须先停止接纳任务的 consumer，避免 wait 返回后又注册任务。
    pub(crate) async fn wait(&self) {
        self.tasks.wait().await;
    }
}

impl Drop for AskExecutor {
    fn drop(&mut self) {
        self.close();
    }
}
