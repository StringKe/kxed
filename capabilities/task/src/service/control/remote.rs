use super::decode_typed;
use super::wire::{
    encode_request, TaskCancelReply, TaskControlMismatch, TaskResultReply, TaskStatusReply,
};
use crate::handle::{TaskControl, TaskResult};
use crate::metrics::ResultReadOutcome;
use crate::service::{ServiceInner, TaskService};
use crate::{
    CancelOutcome, ResultReadError, TaskControlError, TaskControlOp, TaskControlUnreachable,
    TaskFuture, TaskHandle, TaskId, TaskLookupError, TaskOutcome, TaskOwnerTag, TaskSpec,
    TaskStatus, TaskStatusError,
};
use bytes::Bytes;
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};

type SettledOutcome<T> = Arc<TaskOutcome<<T as TaskSpec>::Output, <T as TaskSpec>::Error>>;

/// 非 coordinator 进程持有的 handle 实现：三个操作都只打解析出来的那一个
/// owner。status 与 result 是纯读，cancel 幂等，因此通信失败一律报
/// `OwnerUnavailable`，既不推断结果也不换一个进程重放。
pub(in crate::service) struct RemoteControl<T: TaskSpec> {
    pub local: Arc<ServiceInner>,
    pub target: TaskOwnerTag,
    pub id: TaskId,
    /// 解码成功的终态只解一次。同一个 handle 的多个 waiter 因此 O(1) clone 同
    /// 一个 `Arc`；owner 的 retention 到期后，已经交给调用方的结果仍归调用方。
    pub settled: OnceLock<SettledOutcome<T>>,
    pub marker: PhantomData<T>,
}

impl<T: TaskSpec> RemoteControl<T> {
    async fn ask<R: DeserializeOwned>(
        &self,
        op: TaskControlOp,
    ) -> Result<R, TaskControlUnreachable> {
        let deadline = self.local.settings.control_deadline();
        let Some(request) = encode_request::<T>(self.id, deadline) else {
            return Err(TaskControlUnreachable::NotDelivered);
        };
        let reply = self
            .local
            .control
            .send_to(self.target, op, request, deadline)
            .await?;
        crate::codec::decode_bounded(&reply).map_err(|_| TaskControlUnreachable::Indeterminate)
    }
}

impl<T: TaskSpec> TaskControl<T> for RemoteControl<T> {
    fn status(&self) -> TaskFuture<'_, Result<TaskStatus, TaskStatusError>> {
        Box::pin(async move {
            let reply: TaskStatusReply = self
                .ask(TaskControlOp::Status)
                .await
                .map_err(|_| TaskStatusError::OwnerUnavailable)?;
            match reply {
                TaskStatusReply::Found(status) => Ok(status),
                // owner 还在，但 retention 已清理这条记录，或同一 id 上换成了别的
                // 声明：这个 handle 指向的 Task 已经读不到，不能拿旧状态糊弄调用方。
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
            let floor = self.local.settings.control_deadline();
            loop {
                let started = tokio::time::Instant::now();
                let reply: TaskResultReply = self
                    .ask(TaskControlOp::Result)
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
                    // owner 已经用完它那份预算；这里补足不足一个 deadline 的部分，
                    // 轮询率因此恒 <= 1/control_deadline，不随对端行为漂移。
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
                .ask(TaskControlOp::Cancel)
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
    /// 只缓存解码成功的终态。`Expired` / `NotFound` 说的是 owner 此刻的台账状态，
    /// 缓存它们会把一次瞬时观察冻成永久结论。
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
    /// 本进程没有这条记录时向全部成员各发一次 Status，第一个 `Found` 即为 owner 并取消其余请求；
    /// 全员都回 `NotFound` 才是真正的不存在，只要有一个成员没给出结论就报
    /// `OwnerUnavailable`，绝不把「问不到」写成「不存在」。
    pub(in crate::service) async fn lookup_remote<T: TaskSpec>(
        &self,
        id: TaskId,
    ) -> Result<TaskHandle<T>, TaskLookupError> {
        let deadline = self.inner.settings.control_deadline();
        let Some(request) = encode_request::<T>(id, deadline) else {
            return Err(TaskLookupError::OwnerUnavailable);
        };
        let mut replies = self
            .inner
            .control
            .broadcast(TaskControlOp::Status, request, deadline);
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

/// 对端答了一段本进程读不懂的字节：不能据此断言记录不存在，只能算它没有给出
/// 结论，让 `lookup` 报 owner 不可达。
fn decode_status(bytes: Bytes) -> Result<TaskStatusReply, TaskControlUnreachable> {
    crate::codec::decode_bounded(&bytes).map_err(|_| TaskControlUnreachable::Indeterminate)
}

/// 对端只回传 identity 是否匹配，类型不符时不能推断实际声明名称。
fn mismatch_error<T: TaskSpec>(found: TaskControlMismatch) -> TaskLookupError {
    if found.actual_kind != T::KEY || found.identity_differs {
        return TaskLookupError::TypeMismatch {
            expected_kind: T::KEY,
            actual_kind: found.actual_kind,
        };
    }
    TaskLookupError::SchemaMismatch {
        expected_identity: T::IDENTITY,
        expected_version: T::VERSION,
        actual_identity: T::IDENTITY.to_owned(),
        actual_version: found.actual_version,
    }
}
