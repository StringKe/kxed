use crate::RemoteRejection;
use std::future::Future;
use std::sync::Mutex;
use tokio::task::{AbortHandle, JoinHandle};
use tokio_util::task::TaskTracker;

#[derive(Default)]
pub(crate) struct RemoteTasks {
    state: Mutex<State>,
    tracker: TaskTracker,
}

#[derive(Default)]
struct State {
    closed: bool,
    aborts: Vec<AbortHandle>,
}

impl RemoteTasks {
    pub fn spawn<F>(&self, work: F) -> Result<JoinHandle<F::Output>, RemoteRejection>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.closed {
            return Err(RemoteRejection::Closed);
        }
        state.aborts.retain(|task| !task.is_finished());
        // 启动和登记共用关闭锁，shutdown 才不会漏掉已取得容量的迟到请求。
        let handle = self.tracker.spawn(work);
        state.aborts.push(handle.abort_handle());
        Ok(handle)
    }

    pub fn abort_and_close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.closed = true;
        self.tracker.close();
        for task in state.aborts.drain(..) {
            task.abort();
        }
    }

    pub async fn wait(&self) {
        // abort 只请求取消，必须等 handler future 析构后才能释放它依赖的资源。
        self.tracker.wait().await;
    }
}

impl Drop for RemoteTasks {
    fn drop(&mut self) {
        self.abort_and_close();
    }
}
