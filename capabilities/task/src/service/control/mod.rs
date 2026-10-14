#[cfg(all(test, feature = "storage-sqlite"))]
mod exclusive_tests;
#[cfg(test)]
mod golden;
pub(super) mod maintenance;
mod maintenance_file;
#[cfg(test)]
mod maintenance_file_tests;
#[cfg(test)]
mod maintenance_tests;
#[cfg(test)]
mod queue_tests;
pub(super) mod queues;
mod remote;
pub(super) mod rows;
pub(super) mod stored;
#[cfg(test)]
mod tests;
mod wire;

use super::{ServiceInner, TaskService};
use crate::codec::{decode_bounded, decode_payload};
use crate::entry::{Entry, ResultSnapshot, StoredOutcome, StoredResult};
use crate::handle::TaskControl;
use crate::handle::TaskResult;
use crate::metrics::ResultReadOutcome;
use crate::{
    CancelOutcome, ResultReadError, TaskControlError, TaskFailure, TaskFuture, TaskOutcome,
    TaskSettings, TaskSpec, TaskStatus, TaskStatusError,
};
use std::any::Any;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;
#[cfg(feature = "fuzz")]
pub(crate) use wire::{TaskCancelReply, TaskControlRequest, TaskResultReply, TaskStatusReply};

impl TaskService {
    /// drain 超时后为持久任务的 finish、interrupt 与 release 留出的停机收尾预算；
    /// 没有持久存储时为零。facade 的 Task 屏障与 TaskPlugin 的 drain 用同一算式。
    pub fn shutdown_reserve(&self, remaining: Duration) -> Duration {
        if self.inner.durable.get().is_none() {
            return Duration::ZERO;
        }
        Self::shutdown_reserve_for(&self.inner.settings, remaining)
    }

    pub fn shutdown_reserve_for(settings: &TaskSettings, remaining: Duration) -> Duration {
        (settings.control_deadline() + settings.storage_poll_interval()).min(remaining / 2)
    }
}

pub(super) struct LocalControl<T: TaskSpec> {
    pub owner: Arc<ServiceInner>,
    pub entry: Arc<Entry>,
    pub marker: PhantomData<T>,
}

impl<T: TaskSpec> TaskControl<T> for LocalControl<T> {
    fn status(&self) -> TaskFuture<'_, Result<TaskStatus, TaskStatusError>> {
        Box::pin(async move { Ok(self.entry.status()) })
    }

    fn result(&self) -> TaskFuture<'_, TaskResult<T>> {
        Box::pin(async move {
            loop {
                let changed = self.entry.changed.notified();
                match self.entry.result_snapshot() {
                    ResultSnapshot::Pending => changed.await,
                    ResultSnapshot::Expired => {
                        self.owner
                            .runtime
                            .metrics
                            .record_read(ResultReadOutcome::Expired);
                        return Err(ResultReadError::ResultExpired);
                    }
                    ResultSnapshot::Stored { wire, decoded } => {
                        let outcome = decoded
                            .get_or_try_init(|| async move {
                                std::panic::catch_unwind(AssertUnwindSafe(|| decode::<T>(&wire)))
                                    .map_err(|_| ResultReadError::Codec)?
                            })
                            .await
                            .inspect_err(|_| {
                                self.owner
                                    .runtime
                                    .metrics
                                    .record_read(ResultReadOutcome::Mismatch);
                            })?
                            .clone();
                        let outcome = outcome
                            .downcast::<TaskOutcome<T::Output, T::Error>>()
                            .map_err(|_| ResultReadError::Codec);
                        self.owner.runtime.metrics.record_read(if outcome.is_ok() {
                            ResultReadOutcome::Ok
                        } else {
                            ResultReadOutcome::Mismatch
                        });
                        return outcome;
                    }
                }
            }
        })
    }

    fn cancel(&self) -> TaskFuture<'_, Result<CancelOutcome, TaskControlError>> {
        Box::pin(cancel_local(&self.owner, &self.entry))
    }
}

/// 内存记录的取消：请求后等到终态，期限内没有结束返回 `Timeout`；结论计入取消指标。
pub(super) async fn cancel_local(
    owner: &ServiceInner,
    entry: &Arc<Entry>,
) -> Result<CancelOutcome, TaskControlError> {
    let requested = owner.runtime.cancel(entry);
    if let CancelOutcome::TooLate { .. } = requested {
        owner.runtime.metrics.record_cancel(true);
        return Ok(requested);
    }
    let wait = async {
        loop {
            let changed = entry.changed.notified();
            let status = entry.status();
            if status.is_terminal() {
                return if status == TaskStatus::Cancelled {
                    CancelOutcome::Cancelled
                } else {
                    CancelOutcome::TooLate { status }
                };
            }
            changed.await;
        }
    };
    tokio::time::timeout(owner.settings.control_deadline(), wait)
        .await
        .map_err(|_| TaskControlError::Timeout)
        .inspect(|outcome| {
            owner
                .runtime
                .metrics
                .record_cancel(matches!(outcome, CancelOutcome::TooLate { .. }))
        })
}

/// `LocalControl` 把解码结果缓存在 `OnceCell` 里跨 handle 复用，`RemoteControl`
/// 每次拿到的是一份新的 wire；两处共用同一条解码、catch_unwind 与 downcast 规则。
pub(crate) fn decode_typed<T: TaskSpec>(wire: &[u8]) -> TaskResult<T> {
    let decoded = std::panic::catch_unwind(AssertUnwindSafe(|| decode::<T>(wire)))
        .map_err(|_| ResultReadError::Codec)??;
    decoded
        .downcast::<TaskOutcome<T::Output, T::Error>>()
        .map_err(|_| ResultReadError::Codec)
}

fn decode<T: TaskSpec>(wire: &[u8]) -> Result<Arc<dyn Any + Send + Sync>, ResultReadError> {
    let stored = decode_bounded::<StoredResult>(wire).codec()?;
    if stored.kind != T::KEY || stored.version != T::VERSION {
        return Err(ResultReadError::Codec);
    }
    let stored = stored.outcome;
    let outcome = match stored {
        StoredOutcome::Succeeded(bytes) => {
            TaskOutcome::Succeeded(decode_payload::<T::Output>(&bytes).codec()?)
        }
        StoredOutcome::FailedBusiness(bytes) => TaskOutcome::Failed(TaskFailure::Business(
            decode_payload::<T::Error>(&bytes).codec()?,
        )),
        StoredOutcome::FailedMap(bytes) => TaskOutcome::Failed(TaskFailure::Map(
            decode_payload::<T::Error>(&bytes).codec()?,
        )),
        StoredOutcome::FailedMapNotSealed => TaskOutcome::Failed(TaskFailure::MapNotSealed),
        StoredOutcome::FailedMapperStateTooLarge { limit } => {
            TaskOutcome::Failed(TaskFailure::MapperStateTooLarge { limit })
        }
        StoredOutcome::FailedChildren(report) => {
            TaskOutcome::Failed(TaskFailure::Children { report })
        }
        StoredOutcome::FailedReduce(bytes) => TaskOutcome::Failed(TaskFailure::Reduce(
            decode_payload::<T::Error>(&bytes).codec()?,
        )),
        StoredOutcome::RetryExhausted { attempts, last } => {
            TaskOutcome::Failed(TaskFailure::RetryExhausted {
                attempts,
                last: decode_payload::<T::Error>(&last).codec()?,
            })
        }
        StoredOutcome::FailedNotExecuted { attempt } => {
            TaskOutcome::Failed(TaskFailure::NotExecuted { attempt })
        }
        StoredOutcome::FailedIndeterminate { attempt } => {
            TaskOutcome::Failed(TaskFailure::Indeterminate { attempt })
        }
        StoredOutcome::FailedUnreadable => TaskOutcome::Failed(TaskFailure::Unreadable),
        StoredOutcome::FailedPanic => TaskOutcome::Failed(TaskFailure::Panic),
        StoredOutcome::FailedCodec => TaskOutcome::Failed(TaskFailure::Codec),
        StoredOutcome::FailedResultTooLarge { limit } => {
            TaskOutcome::Failed(TaskFailure::ResultTooLarge { limit })
        }
        StoredOutcome::FailedAttemptTimeout { attempt } => {
            TaskOutcome::Failed(TaskFailure::AttemptTimeout { attempt })
        }
        StoredOutcome::FailedNoExecutor => TaskOutcome::Failed(TaskFailure::NoExecutor),
        StoredOutcome::Cancelled => TaskOutcome::Cancelled,
        StoredOutcome::DeadlineExceeded => TaskOutcome::DeadlineExceeded,
        StoredOutcome::Lost => TaskOutcome::Lost,
    };
    Ok(Arc::new(outcome))
}

trait CodecResult<T> {
    fn codec(self) -> Result<T, ResultReadError>;
}

impl<T, E> CodecResult<T> for Result<T, E> {
    fn codec(self) -> Result<T, ResultReadError> {
        self.map_err(|_| ResultReadError::Codec)
    }
}
