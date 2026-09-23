use super::decode_typed;
use crate::entry::{StoredOutcome, StoredResult};
use crate::handle::{TaskControl, TaskResult};
use crate::metrics::ResultReadOutcome;
use crate::service::ServiceInner;
use crate::storage::{TaskSnapshot, TaskStore, TaskStoreError};
use crate::{
    CancelOutcome, ResultReadError, TaskControlError, TaskFuture, TaskId, TaskLookupError,
    TaskSpec, TaskStatus, TaskStatusError,
};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

pub(in crate::service) struct StoredControl<T: TaskSpec> {
    pub owner: Arc<ServiceInner>,
    pub id: TaskId,
    pub marker: PhantomData<T>,
    pub decoded: tokio::sync::OnceCell<Arc<crate::TaskOutcome<T::Output, T::Error>>>,
}

impl<T: TaskSpec> TaskControl<T> for StoredControl<T> {
    fn status(&self) -> TaskFuture<'_, Result<TaskStatus, TaskStatusError>> {
        Box::pin(async move {
            let durable = self.owner.durable.get().expect("stored handle has storage");
            inspect::<T>(
                &*durable.store,
                self.id,
                self.owner.settings.control_deadline,
            )
            .await
            .map(|snapshot| snapshot.status)
            .map_err(|error| match error {
                TaskLookupError::Storage(error) => TaskStatusError::Storage(error),
                _ => TaskStatusError::NotFound,
            })
        })
    }

    fn result(&self) -> TaskFuture<'_, TaskResult<T>> {
        Box::pin(async move {
            let durable = self.owner.durable.get().expect("stored handle has storage");
            let mut changed = durable.signals.settled.subscribe();
            loop {
                let snapshot = inspect::<T>(
                    &*durable.store,
                    self.id,
                    self.owner.settings.control_deadline,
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
                let poll = tokio::time::sleep(self.owner.settings.storage_poll_interval);
                tokio::pin!(poll);
                loop {
                    tokio::select! {
                        signal = changed.recv() => match signal {
                            Ok(id) if id != self.id => continue,
                            _ => break,
                        },
                        () = &mut poll => break,
                    }
                }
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
}

impl<T: TaskSpec> StoredControl<T> {
    async fn cancel_stored(&self) -> Result<CancelOutcome, TaskControlError> {
        let durable = self.owner.durable.get().expect("stored handle has storage");
        let snapshot = inspect::<T>(
            &*durable.store,
            self.id,
            self.owner.settings.control_deadline,
        )
        .await
        .map_err(|error| match error {
            TaskLookupError::Storage(error) => TaskControlError::Storage(error),
            _ => TaskControlError::NotFound,
        })?;
        if snapshot.status.is_terminal() {
            return Ok(cancel_outcome(snapshot.status));
        }
        let result = StoredResult {
            kind: T::KIND,
            version: T::VERSION,
            outcome: StoredOutcome::Cancelled,
        };
        let wire = crate::codec::encode_bounded(&result, crate::MIN_ENCODED_RESULT_BYTES)
            .map_err(|_| TaskControlError::Storage(TaskStoreError::InvalidRecord))?;
        let status = tokio::time::timeout(
            self.owner.settings.control_deadline,
            durable
                .store
                .cancel(self.id, wire, self.owner.settings.result_ttl),
        )
        .await
        .map_err(|_| TaskControlError::Storage(TaskStoreError::CommitUnknown(self.id)))?
        .map_err(TaskControlError::Storage)?
        .ok_or(TaskControlError::NotFound)?;
        if status == TaskStatus::Cancelled {
            if let Some(entry) = self.owner.runtime.lookup(self.id) {
                self.owner.runtime.cancel(&entry);
            }
        }
        durable.signals.settled(self.id);
        Ok(cancel_outcome(status))
    }
}

fn cancel_outcome(status: TaskStatus) -> CancelOutcome {
    if status == TaskStatus::Cancelled {
        CancelOutcome::Cancelled
    } else {
        CancelOutcome::TooLate { status }
    }
}

pub(in crate::service) async fn inspect<T: TaskSpec>(
    store: &dyn TaskStore,
    id: TaskId,
    timeout: Duration,
) -> Result<TaskSnapshot, TaskLookupError> {
    let snapshot = tokio::time::timeout(timeout, store.inspect(id))
        .await
        .map_err(|_| TaskLookupError::Storage(TaskStoreError::Unavailable))?
        .map_err(TaskLookupError::Storage)?
        .ok_or(TaskLookupError::NotFound)?;
    if snapshot.task_type.kind != T::KIND {
        return Err(TaskLookupError::TypeMismatch {
            expected_kind: T::KIND,
            actual_kind: snapshot.task_type.kind,
        });
    }
    if snapshot.task_type.identity != T::IDENTITY || snapshot.task_type.version != T::VERSION {
        return Err(TaskLookupError::SchemaMismatch {
            expected_identity: T::IDENTITY,
            expected_version: T::VERSION,
            actual_identity: snapshot.task_type.identity,
            actual_version: snapshot.task_type.version,
        });
    }
    Ok(snapshot)
}
