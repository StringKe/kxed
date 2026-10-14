use crate::contract::{TaskFuture, TaskSpec};
use crate::{
    BatchProgress, CancelOutcome, ResultReadError, TaskControlError, TaskId, TaskOutcome,
    TaskOutputError, TaskStatus, TaskStatusError,
};
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

pub type TaskResult<T> =
    Result<Arc<TaskOutcome<<T as TaskSpec>::Output, <T as TaskSpec>::Error>>, ResultReadError>;

/// 类型上不约束 `T: TaskSpec`：`Submit` 的 `Future` 实现因此不带这条约束，缺 `#[task]` 的报错只落在 `submit` 上。
pub struct TaskHandle<T> {
    id: TaskId,
    control: Arc<dyn TaskControl<T>>,
}

impl<T: TaskSpec> TaskHandle<T> {
    pub(crate) fn new(id: TaskId, control: Arc<dyn TaskControl<T>>) -> Self {
        Self { id, control }
    }

    pub const fn id(&self) -> TaskId {
        self.id
    }

    pub async fn status(&self) -> Result<TaskStatus, TaskStatusError> {
        self.control.status().await
    }

    /// 等到终态后取结果：成功给出 `T::Output`，其余终态与读取失败都进 `TaskOutputError`，可直接 `?` 成 `AppErr`。
    pub async fn output(&self) -> Result<T::Output, TaskOutputError<T::Error>> {
        let outcome = self.outcome().await.map_err(TaskOutputError::Read)?;
        TaskOutputError::split(owned(outcome)?)
    }

    /// 完整终态，只在需要区分每一种结局时使用；一般写 [`TaskHandle::output`]。
    pub async fn outcome(&self) -> TaskResult<T> {
        self.control.result().await
    }

    pub async fn cancel(&self) -> Result<CancelOutcome, TaskControlError> {
        self.control.cancel().await
    }

    /// Map 与 MapReduce root 的批次进度：已 emit 的 child 数与成功、失败、取消的计数，任一进程读到同一份。
    /// 不是图 root、root 还没开始 map 或记录已清理时为 `None`；需要持久 Task 存储，内存模式总是 `None`。
    pub async fn progress(&self) -> Result<Option<BatchProgress>, TaskStatusError> {
        if T::MODE == crate::TaskMode::Normal {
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
        Err(shared) => crate::codec::encode_payload(shared.as_ref(), usize::MAX)
            .and_then(|bytes| crate::codec::decode_payload(&bytes))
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
