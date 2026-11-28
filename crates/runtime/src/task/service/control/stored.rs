use super::decode_typed;
use crate::task::handle::{TaskControl, TaskResult};
use crate::task::metrics::{ControlRejection, ResultReadOutcome};
use crate::task::service::ServiceInner;
use crate::task::storage::{Inspection, StoredTaskType, TaskSnapshot, TaskStore, TaskStoreError};
use crate::task::{
    CancelOutcome, ResultReadError, TaskControlError, TaskFuture, TaskId, TaskLookupError,
    TaskSpec, TaskStatus, TaskStatusError,
};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

pub(in crate::task::service) struct StoredControl<T: TaskSpec> {
    pub owner: Arc<ServiceInner>,
    pub id: TaskId,
    pub marker: PhantomData<T>,
    pub decoded: tokio::sync::OnceCell<Arc<crate::task::TaskOutcome<T::Output, T::Error>>>,
}

impl<T: TaskSpec> TaskControl<T> for StoredControl<T> {
    fn status(&self) -> TaskFuture<'_, Result<TaskStatus, TaskStatusError>> {
        Box::pin(async move {
            let durable = self.owner.durable.get().expect("stored handle has storage");
            inspect::<T>(
                &*durable.store,
                self.id,
                self.owner.settings.control_timeout(),
            )
            .await
            .map(|snapshot| snapshot.status)
            .map_err(|error| match error {
                TaskLookupError::Storage(error) => TaskStatusError::Storage(error),
                TaskLookupError::Expired => TaskStatusError::Expired,
                _ => TaskStatusError::NotFound,
            })
        })
    }

    fn result(&self) -> TaskFuture<'_, TaskResult<T>> {
        Box::pin(async move {
            let durable = self.owner.durable.get().expect("stored handle has storage");
            let mut changed = durable.results.subscribe(self.id);
            loop {
                let snapshot = inspect::<T>(
                    &*durable.store,
                    self.id,
                    self.owner.settings.control_timeout(),
                )
                .await
                .map_err(|error| match error {
                    TaskLookupError::Storage(error) => ResultReadError::Storage(error),
                    TaskLookupError::NotFound => {
                        self.owner
                            .runtime
                            .metrics
                            .record_read(ResultReadOutcome::NotFound);
                        ResultReadError::NotFound
                    }
                    TaskLookupError::Expired => {
                        self.owner
                            .runtime
                            .metrics
                            .record_read(ResultReadOutcome::Expired);
                        ResultReadError::ResultExpired
                    }
                    _ => {
                        self.owner
                            .runtime
                            .metrics
                            .record_read(ResultReadOutcome::Mismatch);
                        ResultReadError::Codec
                    }
                })?;
                if let Some(wire) = snapshot.result {
                    let result = self
                        .decoded
                        .get_or_try_init(|| async { decode_typed::<T>(&wire) })
                        .await
                        .cloned();
                    self.owner.runtime.metrics.record_read(if result.is_ok() {
                        ResultReadOutcome::Ok
                    } else {
                        ResultReadOutcome::Mismatch
                    });
                    return result;
                }
                changed.changed().await;
            }
        })
    }

    fn cancel(&self) -> TaskFuture<'_, Result<CancelOutcome, TaskControlError>> {
        Box::pin(async move {
            let result = self.cancel_stored().await?;
            self.owner
                .runtime
                .metrics
                .record_cancel(matches!(result, CancelOutcome::TooLate { .. }));
            Ok(result)
        })
    }

    fn progress(
        &self,
    ) -> TaskFuture<'_, Result<Option<crate::task::BatchProgress>, TaskStatusError>> {
        Box::pin(async move {
            let durable = self.owner.durable.get().expect("stored handle has storage");
            let read = crate::task::storage::GraphStore::batch_progress(&*durable.store, self.id);
            tokio::time::timeout(self.owner.settings.control_timeout(), read)
                .await
                .map_err(|_| TaskStatusError::Storage(TaskStoreError::Unavailable))?
                .map_err(TaskStatusError::Storage)
        })
    }
}

impl<T: TaskSpec> StoredControl<T> {
    async fn cancel_stored(&self) -> Result<CancelOutcome, TaskControlError> {
        let durable = self.owner.durable.get().expect("stored handle has storage");
        let snapshot = inspect::<T>(
            &*durable.store,
            self.id,
            self.owner.settings.control_timeout(),
        )
        .await
        .map_err(control_error)?;
        cancel_snapshot(&self.owner, self.id, snapshot).await
    }
}

/// 存储故障与 id 文本不合法不是对「这条记录在不在」的回答，不计入 lookup 指标。
pub(in crate::task::service) fn lookup_outcome<V>(
    found: &Result<V, TaskLookupError>,
) -> Option<ResultReadOutcome> {
    match found {
        Ok(_) => Some(ResultReadOutcome::Ok),
        Err(TaskLookupError::NotFound) => Some(ResultReadOutcome::NotFound),
        Err(TaskLookupError::Expired) => Some(ResultReadOutcome::Expired),
        Err(TaskLookupError::TypeMismatch { .. } | TaskLookupError::SchemaMismatch { .. }) => {
            Some(ResultReadOutcome::Mismatch)
        }
        Err(_) => None,
    }
}

/// 查不到或类型不符对取消来说都是没有作用对象。
pub(in crate::task::service) fn control_error(error: TaskLookupError) -> TaskControlError {
    match error {
        TaskLookupError::Storage(error) => TaskControlError::Storage(error),
        _ => TaskControlError::NotFound,
    }
}

/// 取消结果按快照里的声明写入，类型化 handle 与按 id 取消共用这一份写入路径。
pub(in crate::task::service) async fn cancel_snapshot(
    owner: &ServiceInner,
    id: TaskId,
    snapshot: TaskSnapshot,
) -> Result<CancelOutcome, TaskControlError> {
    let durable = owner
        .durable
        .get()
        .expect("stored cancellation has storage");
    if snapshot.status.is_terminal() {
        return Ok(cancel_outcome(snapshot.status));
    }
    let wire = cancelled_result(&snapshot.task_type)?;
    let deadline = crate::task::runtime::deadline_after(owner.settings.control_timeout());
    let status = durable
        .store
        .cancel_by(
            id,
            wire,
            owner.settings.result_ttl,
            kxed_core::audit::current_actor(),
            deadline,
        )
        .await
        .map_err(|error| {
            if error == TaskStoreError::Overloaded {
                let metrics = &owner.runtime.metrics;
                metrics.record_control_reject(ControlRejection::StorageGate);
            }
            TaskControlError::Storage(error)
        })?
        .ok_or(TaskControlError::NotFound)?;
    if status == TaskStatus::Cancelled {
        if let Some(entry) = owner.runtime.get(id) {
            owner.runtime.cancel(&entry);
        }
    }
    durable.signals.settled(id);
    Ok(cancel_outcome(status))
}

/// 取消写入的结果按记录的声明编码，读结果的 handle 据此核对类型。
pub(in crate::task::service) fn cancelled_result(
    task_type: &StoredTaskType,
) -> Result<bytes::Bytes, TaskControlError> {
    crate::task::storage::cancelled_result(task_type).map_err(TaskControlError::Storage)
}

fn cancel_outcome(status: TaskStatus) -> CancelOutcome {
    if status == TaskStatus::Cancelled {
        CancelOutcome::Cancelled
    } else {
        CancelOutcome::TooLate { status }
    }
}

/// 不比对声明的读取：命令行只有 id 文本，没有可比对的 `T`。
pub(in crate::task::service) async fn inspect_snapshot(
    store: &dyn TaskStore,
    id: TaskId,
    timeout: Duration,
) -> Result<TaskSnapshot, TaskLookupError> {
    let inspection = tokio::time::timeout(timeout, store.inspect(id))
        .await
        .map_err(|_| TaskLookupError::Storage(TaskStoreError::Unavailable))?
        .map_err(TaskLookupError::Storage)?;
    match inspection {
        Inspection::Found(snapshot) => Ok(snapshot),
        Inspection::Expired { .. } => Err(TaskLookupError::Expired),
        Inspection::Absent => Err(TaskLookupError::NotFound),
    }
}

pub(in crate::task::service) async fn inspect<T: TaskSpec>(
    store: &dyn TaskStore,
    id: TaskId,
    timeout: Duration,
) -> Result<TaskSnapshot, TaskLookupError> {
    let snapshot = inspect_snapshot(store, id, timeout).await?;
    if snapshot.task_type.kind != T::KEY {
        return Err(TaskLookupError::TypeMismatch {
            expected_kind: T::KEY,
            actual_kind: snapshot.task_type.kind,
        });
    }
    if snapshot.task_type.name != T::NAME || snapshot.task_type.version != T::VERSION {
        return Err(TaskLookupError::SchemaMismatch {
            expected_name: T::NAME,
            actual_name: snapshot.task_type.name,
        });
    }
    Ok(snapshot)
}
