use super::decode_typed;
use super::wire::{
    encode_request, TaskCancelReply, TaskControlMismatch, TaskResultReply, TaskStatusReply,
};
use crate::task::handle::{TaskControl, TaskResult};
use crate::task::metrics::ResultReadOutcome;
use crate::task::service::{ServiceInner, TaskService};
use crate::task::{
    CancelOutcome, ResultReadError, TaskControlError, TaskControlOperation, TaskControlUnreachable,
    TaskFuture, TaskHandle, TaskId, TaskLookupError, TaskOutcome, TaskOwnerTag, TaskSpec,
    TaskStatus, TaskStatusError,
};
use bytes::Bytes;
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};

type SettledOutcome<T> = Arc<TaskOutcome<<T as TaskSpec>::Output, <T as TaskSpec>::Error>>;

/// 非协调节点持有的远端任务控制句柄：向锁定的持有节点转发状态查询、结果读取与幂等取消，通信失败统一返回 `OwnerUnavailable`。
pub(in crate::task::service) struct RemoteControl<T: TaskSpec> {
    pub local: Arc<ServiceInner>,
    pub target: TaskOwnerTag,
    pub id: TaskId,
    /// 缓存首次成功解码的终态结果，供同一句柄的多个等待者共享并独立于持有节点的保留期。
    pub settled: OnceLock<SettledOutcome<T>>,
    pub marker: PhantomData<T>,
}

impl<T: TaskSpec> RemoteControl<T> {
    async fn ask<R: DeserializeOwned>(
        &self,
        op: TaskControlOperation,
    ) -> Result<R, TaskControlUnreachable> {
        let deadline = self.local.settings.control_timeout();
        let Some(request) = encode_request::<T>(self.id, deadline) else {
            return Err(TaskControlUnreachable::NotDelivered);
        };
        let reply = self
            .local
            .control
            .send_to(self.target, op, request, deadline)
            .await?;
        crate::task::codec::decode_bounded(&reply)
            .map_err(|_| TaskControlUnreachable::Indeterminate)
    }
}

impl<T: TaskSpec> TaskControl<T> for RemoteControl<T> {
    fn status(&self) -> TaskFuture<'_, Result<TaskStatus, TaskStatusError>> {
        Box::pin(async move {
            let reply: TaskStatusReply = self
                .ask(TaskControlOperation::Status)
                .await
                .map_err(|_| TaskStatusError::OwnerUnavailable)?;
            match reply {
                TaskStatusReply::Found(status) => Ok(status),
                // 持有节点可达但记录已超出保留期或归属不同声明，直接返回 `NotFound`。
                TaskStatusReply::NotFound | TaskStatusReply::Mismatch(_) => {
                    Err(TaskStatusError::NotFound)
                }
            }
        })
    }

    fn result(&self) -> TaskFuture<'_, TaskResult<T>> {
        Box::pin(async move {
            if let Some(outcome) = self.settled.get() {
                return Ok(outcome.clone());
            }
            let floor = self.local.settings.control_timeout();
            loop {
                let started = tokio::time::Instant::now();
                let reply: TaskResultReply = self
                    .ask(TaskControlOperation::Result)
                    .await
                    .map_err(|_| ResultReadError::OwnerUnavailable)?;
                match reply {
                    TaskResultReply::Stored(wire) => return self.decode_stored(&wire),
                    TaskResultReply::Expired => {
                        self.record(ResultReadOutcome::Expired);
                        return Err(ResultReadError::ResultExpired);
                    }
                    TaskResultReply::NotFound | TaskResultReply::Mismatch(_) => {
                        self.record(ResultReadOutcome::NotFound);
                        return Err(ResultReadError::NotFound);
                    }
                    // 补足不足一个 control_timeout 的剩余间隔，使轮询频率上限恒定。
                    TaskResultReply::Pending => {
                        let elapsed = started.elapsed();
                        if elapsed < floor {
                            tokio::time::sleep(floor - elapsed).await;
                        }
                    }
                }
            }
        })
    }

    fn cancel(&self) -> TaskFuture<'_, Result<CancelOutcome, TaskControlError>> {
        Box::pin(async move {
            let reply: TaskCancelReply = self
                .ask(TaskControlOperation::Cancel)
                .await
                .map_err(|_| TaskControlError::OwnerUnavailable)?;
            match reply {
                TaskCancelReply::Cancelled => Ok(CancelOutcome::Cancelled),
                TaskCancelReply::TooLate(status) => Ok(CancelOutcome::TooLate { status }),
                TaskCancelReply::Timeout => Err(TaskControlError::Timeout),
                TaskCancelReply::NotFound | TaskCancelReply::Mismatch(_) => {
                    Err(TaskControlError::NotFound)
                }
            }
        })
    }
}

impl<T: TaskSpec> RemoteControl<T> {
    /// 仅缓存成功解码的终态，`Expired` 与 `NotFound` 代表瞬时观测而不固化缓存。
    fn decode_stored(&self, wire: &[u8]) -> TaskResult<T> {
        let decoded = decode_typed::<T>(wire);
        self.record(if decoded.is_ok() {
            ResultReadOutcome::Ok
        } else {
            ResultReadOutcome::Mismatch
        });
        let outcome = decoded?;
        Ok(self.settled.get_or_init(|| outcome).clone())
    }

    fn record(&self, outcome: ResultReadOutcome) {
        self.local.runtime.metrics.record_read(outcome);
    }
}

impl TaskService {
    /// 向全体集群成员广播状态查询：首个 `Found` 锁定持有节点；全员确认 `NotFound` 才返回不存在，任一成员未给出确定结论则返回 `OwnerUnavailable`。
    pub(in crate::task::service) async fn lookup_remote<T: TaskSpec>(
        &self,
        id: TaskId,
    ) -> Result<TaskHandle<T>, TaskLookupError> {
        let deadline = self.inner.settings.control_timeout();
        let Some(request) = encode_request::<T>(id, deadline) else {
            return Err(TaskLookupError::OwnerUnavailable);
        };
        let mut replies =
            self.inner
                .control
                .broadcast(TaskControlOperation::Status, request, deadline);
        let mut unresolved = false;
        let mut mismatch: Option<TaskControlMismatch> = None;
        while let Some((tag, reply)) = replies.next().await {
            match reply.and_then(decode_status) {
                Ok(TaskStatusReply::Found(_)) => return Ok(self.make_remote_handle::<T>(id, tag)),
                Ok(TaskStatusReply::Mismatch(found)) => mismatch = mismatch.or(Some(found)),
                Ok(TaskStatusReply::NotFound) => {}
                Err(_) => unresolved = true,
            }
        }
        // Mismatch 是权威结论：TaskId 全局唯一，另一个成员不可达不会改变它的声明。
        if let Some(found) = mismatch {
            return Err(mismatch_error::<T>(found));
        }
        if unresolved {
            return Err(TaskLookupError::OwnerUnavailable);
        }
        self.inner
            .runtime
            .metrics
            .record_read(ResultReadOutcome::NotFound);
        Err(TaskLookupError::NotFound)
    }

    fn make_remote_handle<T: TaskSpec>(&self, id: TaskId, target: TaskOwnerTag) -> TaskHandle<T> {
        let control: Arc<dyn TaskControl<T>> = Arc::new(RemoteControl::<T> {
            local: self.inner.clone(),
            target,
            id,
            settled: OnceLock::new(),
            marker: PhantomData,
        });
        TaskHandle::new(id, control)
    }
}

/// 对端应答无法解码时按未知状态处理，使 `lookup_task` 返回 `OwnerUnavailable` 而非误判不存在。
fn decode_status(bytes: Bytes) -> Result<TaskStatusReply, TaskControlUnreachable> {
    crate::task::codec::decode_bounded(&bytes).map_err(|_| TaskControlUnreachable::Indeterminate)
}

/// 对端只回传声明名是否匹配，类型不符时不能推断实际声明名称。
fn mismatch_error<T: TaskSpec>(found: TaskControlMismatch) -> TaskLookupError {
    if found.actual_kind != T::KEY || found.name_differs {
        return TaskLookupError::TypeMismatch {
            expected_kind: T::KEY,
            actual_kind: found.actual_kind,
        };
    }
    TaskLookupError::SchemaMismatch {
        expected_name: T::NAME,
        actual_name: T::NAME.to_owned(),
    }
}
