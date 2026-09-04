use crate::{IdempotencyKey, TaskId, TaskOrigin};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// N=1 只返回本机 route；Remote 不携带 NodeId，避免业务 API 选择执行面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRoute {
    Local,
    Remote,
}

/// 跨进程 Task frame 的净荷上限：Fabric 单帧 payload 上限减去 wire header 预留。
/// 声明期按它 fail-closed，保证同一份 handler 在 N=1 与 N>1 下都能跑完，
/// 而不是 N=1 成功、N>1 因为帧超限落成终态。
pub const MAX_REMOTE_ENCODED_BYTES: usize = 64 * 1024 - 1024;

/// 远端执行请求携带完整 identity：TaskId、attempt、origin、context deadline 与
/// 幂等 key 由 coordinator 决定，远端只负责按这些值重建 `TaskContext`；
/// `identity` / `version` 让远端在滚动升级期 fail-closed，而不是让 postcard 错解 payload。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteExecuteRequest {
    pub kind: u16,
    pub identity: String,
    pub version: u32,
    pub task_id: TaskId,
    pub attempt: u32,
    pub origin: TaskOrigin,
    pub context_deadline_unix_millis: Option<u64>,
    pub idempotency_key: Option<IdempotencyKey>,
    pub result_limit: u32,
    pub payload: Bytes,
}

/// 远端在执行 handler 之前拒绝这次请求的原因。全部四种都表示 handler 一次也没有
/// 运行过，coordinator 因此可以安全地回落本机执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteRejection {
    /// 远端本地 Task admission 没有在预算内拿到 ready/result/running 额度。
    Busy,
    /// 远端已经停止接纳内部工作。
    Closed,
    /// 远端没有这个 kind 的 runner。
    NoExecutor,
    /// kind 对得上但 identity/version/mode 对不上：滚动升级期的 schema 分叉。
    SchemaMismatch,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RemoteExecuteReply {
    Success(Bytes),
    Business(Bytes),
    Reduce(Bytes),
    ResultTooLarge,
    Codec,
    Panic,
    Rejected(RemoteRejection),
}

/// 远端执行的失败分类。coordinator 用它决定这次 attempt 怎么收尾，
/// 三种取值互斥且都不是终态 `Lost`：`Lost` 只留给成员状态确认 coordinator
/// generation 已退休的情形，而 coordinator 就是本进程。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteExecuteError {
    /// 请求确定没有到达远端 handler：同一 attempt 内回落本机执行是安全的。
    NotAttempted,
    /// 请求已经交给传输层但结果未知：不能重放，交给 `RetryPolicy`。
    Indeterminate,
    /// 远端 handler panic。
    Panic,
}

pub type RemoteExecuteFuture =
    Pin<Box<dyn Future<Output = Result<Bytes, RemoteExecuteError>> + Send>>;

pub trait TaskRouteAdapter: Send + Sync {
    fn route(&self) -> TaskRoute;
    fn execute_remote(&self, request: Bytes, deadline: Duration) -> RemoteExecuteFuture;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LocalTaskAdapter;

impl TaskRouteAdapter for LocalTaskAdapter {
    fn route(&self) -> TaskRoute {
        TaskRoute::Local
    }

    fn execute_remote(&self, _request: Bytes, _deadline: Duration) -> RemoteExecuteFuture {
        Box::pin(async { Err(RemoteExecuteError::NotAttempted) })
    }
}

#[derive(Clone)]
pub struct InstalledTaskAdapter {
    inner: Arc<dyn TaskRouteAdapter>,
}

impl InstalledTaskAdapter {
    pub fn new(adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        Self { inner: adapter }
    }

    pub fn local() -> Self {
        Self::new(Arc::new(LocalTaskAdapter))
    }

    pub fn inner(&self) -> Arc<dyn TaskRouteAdapter> {
        self.inner.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalTaskAdapter, TaskRoute, TaskRouteAdapter};

    #[test]
    fn n1_adapter_never_exposes_a_remote_identity() {
        assert_eq!(LocalTaskAdapter.route(), TaskRoute::Local);
    }
}
