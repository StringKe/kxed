use crate::contract::{TaskFuture, TaskSpec};
use crate::{
    CancelOutcome, ResultReadError, TaskControlError, TaskId, TaskOutcome, TaskStatus,
    TaskStatusError,
};
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

pub type TaskResult<T> =
    Result<Arc<TaskOutcome<<T as TaskSpec>::Output, <T as TaskSpec>::Error>>, ResultReadError>;

pub struct TaskHandle<T: TaskSpec> {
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

    pub async fn result(&self) -> TaskResult<T> {
        self.control.result().await
    }

    pub async fn cancel(&self) -> Result<CancelOutcome, TaskControlError> {
        self.control.cancel().await
    }
}

impl<T: TaskSpec> Clone for TaskHandle<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            control: self.control.clone(),
        }
    }
}

impl<T: TaskSpec> Debug for TaskHandle<T> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskHandle")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

pub(crate) trait TaskControl<T: TaskSpec>: Send + Sync + 'static {
    fn status(&self) -> TaskFuture<'_, Result<TaskStatus, TaskStatusError>>;
    fn result(&self) -> TaskFuture<'_, TaskResult<T>>;
    fn cancel(&self) -> TaskFuture<'_, Result<CancelOutcome, TaskControlError>>;
}
