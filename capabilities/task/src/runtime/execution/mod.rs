pub(super) mod dispatch;
pub(super) mod graph;
mod remote;
pub(super) mod worker;

pub(crate) use remote::ForwardedAttempts;
pub(super) use remote::RemoteTasks;

use super::RuntimeShared;
use std::sync::Arc;
use tokio::sync::OwnedSemaphorePermit;

pub(crate) struct ExecutionPermit {
    permit: Option<OwnedSemaphorePermit>,
    shared: Arc<RuntimeShared>,
}

impl ExecutionPermit {
    pub(crate) fn discard(mut self) {
        drop(self.permit.take());
    }

    pub(crate) fn into_raw(mut self) -> Option<OwnedSemaphorePermit> {
        self.permit.take()
    }
}

impl RuntimeShared {
    pub(crate) fn available_execution(&self) -> usize {
        self.local_running.available_permits()
    }

    pub(crate) fn try_execution(self: &Arc<Self>) -> Option<ExecutionPermit> {
        let permit = self.local_running.clone().try_acquire_owned().ok()?;
        Some(ExecutionPermit {
            permit: Some(permit),
            shared: self.clone(),
        })
    }

    pub(crate) async fn raw_execution(&self) -> Option<OwnedSemaphorePermit> {
        self.local_running.clone().acquire_owned().await.ok()
    }

    pub(crate) async fn execution(self: &Arc<Self>) -> Option<ExecutionPermit> {
        let permit = self.local_running.clone().acquire_owned().await.ok()?;
        Some(ExecutionPermit {
            permit: Some(permit),
            shared: self.clone(),
        })
    }
}

impl Drop for ExecutionPermit {
    fn drop(&mut self) {
        if let Some(permit) = self.permit.take() {
            drop(permit);
            // 持久图在 scheduler 之外运行，释放执行位时也必须唤醒内存队列。
            self.shared.notify.notify_one();
        }
    }
}
