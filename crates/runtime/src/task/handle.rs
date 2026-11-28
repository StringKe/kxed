use crate::task::contract::{TaskFuture, TaskSpec};
use crate::task::{
    BatchProgress, CancelOutcome, ResultReadError, TaskControlError, TaskId, TaskOutcome,
    TaskOutputError, TaskStatus, TaskStatusError,
};
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

/// 任务完整终态读取结果类型。
pub type TaskResult<T> =
    Result<Arc<TaskOutcome<<T as TaskSpec>::Output, <T as TaskSpec>::Error>>, ResultReadError>;

/// 已接纳后台任务的类型化操作句柄，支持查询状态、等待输出、取消与读取 Map 进度。
pub struct TaskHandle<T> {
    id: TaskId,
    control: Arc<dyn TaskControl<T>>,
}

impl<T: TaskSpec> TaskHandle<T> {
    pub(crate) fn new(id: TaskId, control: Arc<dyn TaskControl<T>>) -> Self {
        Self { id, control }
    }

    /// 返回任务的唯一标识 [`TaskId`]。
    pub const fn id(&self) -> TaskId {
        self.id
    }

    /// 查询任务当前运行状态。
    pub async fn status(&self) -> Result<TaskStatus, TaskStatusError> {
        self.control.status().await
    }

    /// 等待任务进入终态并提取成功输出；失败、取消、超时或读取异常统一封装为可转为 `AppErr` 的 [`TaskOutputError`]。
    pub async fn output(&self) -> Result<T::Output, TaskOutputError<T::Error>> {
        let outcome = self.outcome().await.map_err(TaskOutputError::Read)?;
        TaskOutputError::split(owned(outcome)?)
    }

    /// 等待并返回包含全部终态变体的 [`TaskOutcome`]；常规业务调用优先使用 [`Self::output`]。
    pub async fn outcome(&self) -> TaskResult<T> {
        self.control.result().await
    }

    /// 请求取消该任务。
    pub async fn cancel(&self) -> Result<CancelOutcome, TaskControlError> {
        self.control.cancel().await
    }

    /// 查询持久化 Map / MapReduce 根任务的子任务汇总进度；普通任务、未启动或显式内存模式下返回 `Ok(None)`。
    pub async fn progress(&self) -> Result<Option<BatchProgress>, TaskStatusError> {
        if T::MODE == crate::task::TaskMode::Normal {
            return Ok(None);
        }
        self.control.progress().await
    }
}

/// 结果在 ledger 里按 `Arc` 缓存共享，拿不到唯一所有权时用业务载荷编码复制一份，不要求 `Output: Clone`。
fn owned<O, E>(outcome: Arc<TaskOutcome<O, E>>) -> Result<TaskOutcome<O, E>, TaskOutputError<E>>
where
    TaskOutcome<O, E>: serde::Serialize + serde::de::DeserializeOwned,
{
    match Arc::try_unwrap(outcome) {
        Ok(outcome) => Ok(outcome),
        Err(shared) => crate::task::codec::encode_payload(shared.as_ref(), usize::MAX)
            .and_then(|bytes| crate::task::codec::decode_payload(&bytes))
            .map_err(|_| TaskOutputError::Read(ResultReadError::Codec)),
    }
}

impl<T> Clone for TaskHandle<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            control: self.control.clone(),
        }
    }
}

impl<T> Debug for TaskHandle<T> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskHandle")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

pub(crate) trait TaskControl<T>: Send + Sync + 'static {
    fn status(&self) -> TaskFuture<'_, Result<TaskStatus, TaskStatusError>>;
    fn result(&self) -> TaskFuture<'_, TaskResult<T>>
    where
        T: TaskSpec;
    fn cancel(&self) -> TaskFuture<'_, Result<CancelOutcome, TaskControlError>>;
    fn progress(&self) -> TaskFuture<'_, Result<Option<BatchProgress>, TaskStatusError>> {
        Box::pin(std::future::ready(Ok(None)))
    }
}
