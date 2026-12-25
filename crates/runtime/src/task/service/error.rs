use crate::task::{TaskRegistryError, TaskSettingsError};

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskServiceError {
    #[error("{0}")]
    Settings(#[source] TaskSettingsError),
    #[error("{0}")]
    Registry(#[source] TaskRegistryError),
    #[error("TaskService requires a Tokio runtime")]
    RuntimeUnavailable,
    #[error("{0}")]
    Storage(#[source] crate::task::storage::TaskStoreError),
    /// 配置了却没有任何 `#[task(queue = ..)]` 用到的队列，多半是拼错了名字。
    #[error(
        "tasks.queues configures queue `{0}`, but no #[task(queue = \"{0}\")] declares it; fix the name or remove the entry"
    )]
    UndeclaredQueue(String),
    /// `tasks.routes` 的声明名不是本 binary 的 Normal `#[task]`，或目标队列没有任何声明用到。
    #[error(
        "tasks.routes routes `{task}` to queue `{queue}`, but `{task}` must name a Normal #[task] in this binary and `{queue}` must be `default` or a queue some #[task(queue = \"..\")] declares; fix the entry or remove it"
    )]
    UndeclaredRoute { task: String, queue: String },
}

impl From<TaskSettingsError> for TaskServiceError {
    fn from(error: TaskSettingsError) -> Self {
        Self::Settings(error)
    }
}

impl From<TaskRegistryError> for TaskServiceError {
    fn from(error: TaskRegistryError) -> Self {
        Self::Registry(error)
    }
}
