use bytes::Bytes;
use kxed_task::{
    RemoteExecuteError, RemoteExecuteFuture, TaskAffinity, TaskRoute, TaskRouteAdapter, TaskService,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 把远端请求原样交给另一个进程内 `TaskService`：远端路径的行为在同一个测试
/// 进程里可观测，而 coordinator 侧的判据仍然走真实的 remote 分支。
pub struct ForwardAdapter {
    pub dest: Arc<TaskService>,
}

impl TaskRouteAdapter for ForwardAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let dest = self.dest.clone();
        Box::pin(async move {
            dest.accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

/// 固定失败的远端：用来锁定每一种 `RemoteExecuteError` 的收尾方式，
/// `calls` 证明 coordinator 只发了一次而不是静默重放。
pub struct DeadAdapter {
    pub error: RemoteExecuteError,
    pub calls: Arc<AtomicUsize>,
}

impl TaskRouteAdapter for DeadAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        _request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let error = self.error;
        Box::pin(async move { Err(error) })
    }
}
