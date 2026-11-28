use crate::task::context::AttemptControl;
use crate::task::{RemoteRejection, TaskId};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::task::{AbortHandle, JoinHandle};
use tokio_util::task::TaskTracker;

/// 已转发到别的进程、还没拿到应答的 attempt。执行端送回的进度按 (TaskId, attempt) 落到这里登记的检查点句柄。
#[derive(Default)]
pub(crate) struct ForwardedAttempts {
    attempts: Mutex<HashMap<(TaskId, u32), Arc<AttemptControl>>>,
}

impl ForwardedAttempts {
    pub fn register(
        self: &Arc<Self>,
        id: TaskId,
        attempt: u32,
        control: Arc<AttemptControl>,
    ) -> ForwardedGuard {
        self.lock().insert((id, attempt), control.clone());
        ForwardedGuard {
            registry: self.clone(),
            key: (id, attempt),
            control,
        }
    }

    pub fn get(&self, id: TaskId, attempt: u32) -> Option<Arc<AttemptControl>> {
        self.lock().get(&(id, attempt)).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(TaskId, u32), Arc<AttemptControl>>> {
        self.attempts
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

/// 远端应答返回或 attempt 被放弃时撤销登记，之后送回的进度得到 `NotFound`。
pub(crate) struct ForwardedGuard {
    registry: Arc<ForwardedAttempts>,
    key: (TaskId, u32),
    control: Arc<AttemptControl>,
}

impl Drop for ForwardedGuard {
    fn drop(&mut self) {
        let mut attempts = self.registry.lock();
        if attempts
            .get(&self.key)
            .is_some_and(|control| Arc::ptr_eq(control, &self.control))
        {
            attempts.remove(&self.key);
        }
    }
}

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
