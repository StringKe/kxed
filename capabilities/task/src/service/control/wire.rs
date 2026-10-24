use crate::context::{ProgressReply, ProgressRequest};
use crate::entry::{Entry, ResultSnapshot};
use crate::metrics::{ControlRejection, TaskMetrics};
use crate::service::TaskService;
use crate::{
    CancelOutcome, TaskControlOperation, TaskId, TaskSpec, TaskStatus, TaskSubmitError,
    MAX_REMOTE_ENCODED_BYTES,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// 调用方的 ask 期限在发帧之前就开始走。owner 用同一个 `control_timeout` 等待，
/// `Pending` 与 `Timeout` 永远追不上期限，跨进程读会整体退化成不可达，因此下发
/// 一份扣掉往返余量的预算。
const OWNER_WAIT_RATIO: f32 = 0.75;

/// 预算的下限。余量按比例扣会把很短的 `control_timeout` 压到没有等待窗口，
/// 每一轮都只能空转一次 ask。
const MIN_OWNER_WAIT: Duration = Duration::from_millis(50);

/// 控制请求携带键、声明名与 VERSION：owner 按自己的记录 fail-closed 比对，滚动
/// 升级期的 VERSION 分叉因此不会被当成同一个 Task 的读写。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct TaskControlRequest {
    pub task_id: TaskId,
    pub kind: u64,
    pub name: String,
    pub version: u32,
    /// 调用方允许 owner 阻塞等待的毫秒数，owner 再按本机 `control_timeout` 取小。
    pub wait_ms: u32,
}

/// 声明名只回传是否匹配，控制面错误应答无需重复携带它。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TaskControlMismatch {
    pub actual_kind: u64,
    pub name_differs: bool,
    pub actual_version: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum TaskStatusReply {
    Found(TaskStatus),
    NotFound,
    Mismatch(TaskControlMismatch),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum TaskResultReply {
    /// owner 已经按下发的预算 long poll 过一轮仍未终态。
    Pending,
    Stored(Bytes),
    Expired,
    NotFound,
    Mismatch(TaskControlMismatch),
}

/// wire 上不复用 `CancelOutcome`：公开业务枚举不该为了一条传输格式背上
/// serde 约束，这里只把它拆成两个自带 `TaskStatus` 的判别式。
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) enum TaskCancelReply {
    Cancelled,
    TooLate(TaskStatus),
    Timeout,
    NotFound,
    Mismatch(TaskControlMismatch),
}

/// owner 侧解析结果。`Mismatch` 只带 kind、声明名差异标记与 VERSION，
/// 不回显请求 payload 或对端的任何字节。
enum Target {
    Entry(Arc<Entry>),
    NotFound,
    Mismatch(TaskControlMismatch),
}

/// 下发给 owner 的等待预算：按比例扣掉往返余量。下限只在仍短于调用方期限时生效，
/// 否则退回比例值，`Pending` 才一定早于调用方期限到达。
pub(crate) fn owner_wait(deadline: Duration) -> Duration {
    let budget = deadline.mul_f32(OWNER_WAIT_RATIO);
    let floored = budget.max(MIN_OWNER_WAIT);
    if floored < deadline {
        floored
    } else {
        budget
    }
}

pub(crate) fn encode_request<T: TaskSpec>(id: TaskId, deadline: Duration) -> Option<Bytes> {
    let wait = owner_wait(deadline).as_millis();
    let request = TaskControlRequest {
        task_id: id,
        kind: T::KEY,
        name: T::NAME.to_owned(),
        version: T::VERSION,
        wait_ms: u32::try_from(wait).unwrap_or(u32::MAX),
    };
    crate::codec::encode_bounded(&request, MAX_REMOTE_ENCODED_BYTES).ok()
}

impl TaskService {
    /// `KIND_TASK_STATUS` / `KIND_TASK_RESULT` / `KIND_TASK_CANCEL` 的接收端。
    /// status 与 result 是纯读，cancel 幂等，因此调用方重发这三个 op 都安全；
    /// 本进程没有记录只回 `NotFound`，绝不代替 owner 编造 outcome。
    pub async fn accept_task_control(
        &self,
        op: TaskControlOperation,
        wire: Bytes,
    ) -> Result<Bytes, TaskSubmitError> {
        if op == TaskControlOperation::Progress {
            return self.accept_progress(wire).await;
        }
        let request: TaskControlRequest =
            crate::codec::decode_bounded(&wire).map_err(|_| TaskSubmitError::Serialization)?;
        let target = self.resolve_control_target(&request);
        let wait = self.owner_budget(&request);
        match op {
            TaskControlOperation::Status => encode(&status_reply(target)),
            TaskControlOperation::Result => {
                let runtime = &self.inner.runtime;
                encode(&result_reply(target, wait, &runtime.result_polls, &runtime.metrics).await)
            }
            TaskControlOperation::Cancel => encode(&self.cancel_reply(target, wait).await),
            TaskControlOperation::Progress => unreachable!("progress frames return above"),
        }
    }

    /// `KIND_TASK_PROGRESS` 的接收端：按 (TaskId, attempt) 找到本进程转发出去、还没收到应答的 attempt，
    /// 进度按本机检查点的规则写入；attempt 已收尾时回 `NotFound`，执行端据此返回 `LeaseLost`。
    async fn accept_progress(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        let request: ProgressRequest =
            crate::codec::decode_bounded(&wire).map_err(|_| TaskSubmitError::Serialization)?;
        let forwarded = &self.inner.runtime.forwarded;
        let reply = match forwarded.get(request.task_id, request.attempt) {
            Some(control) => ProgressReply::of(control.store(request.progress).await),
            None => ProgressReply::NotFound,
        };
        encode(&reply)
    }

    /// 调用方的预算只能缩短本机等待，不能延长：一个恶意或跑飞的 peer 不该把
    /// owner 的 handler 钉在这里超过本机 `control_timeout`。
    fn owner_budget(&self, request: &TaskControlRequest) -> Duration {
        let asked = Duration::from_millis(u64::from(request.wait_ms));
        asked.min(self.inner.settings.control_timeout())
    }

    fn resolve_control_target(&self, request: &TaskControlRequest) -> Target {
        let Some(entry) = self.inner.runtime.get(request.task_id) else {
            return Target::NotFound;
        };
        let name_differs = entry.name != request.name;
        if entry.kind != request.kind || name_differs || entry.version != request.version {
            return Target::Mismatch(TaskControlMismatch {
                actual_kind: entry.kind,
                name_differs,
                actual_version: entry.version,
            });
        }
        Target::Entry(entry)
    }

    async fn cancel_reply(&self, target: Target, wait: Duration) -> TaskCancelReply {
        let entry = match target {
            Target::Entry(entry) => entry,
            Target::NotFound => return TaskCancelReply::NotFound,
            Target::Mismatch(mismatch) => return TaskCancelReply::Mismatch(mismatch),
        };
        if let CancelOutcome::TooLate { status } = self.inner.runtime.cancel(&entry) {
            self.inner.runtime.metrics.record_cancel(true);
            return TaskCancelReply::TooLate(status);
        }
        match tokio::time::timeout(wait, await_terminal(&entry)).await {
            Ok(reply) => {
                self.inner
                    .runtime
                    .metrics
                    .record_cancel(matches!(reply, TaskCancelReply::TooLate(_)));
                reply
            }
            Err(_) => TaskCancelReply::Timeout,
        }
    }
}

fn status_reply(target: Target) -> TaskStatusReply {
    match target {
        Target::Entry(entry) => TaskStatusReply::Found(entry.status()),
        Target::NotFound => TaskStatusReply::NotFound,
        Target::Mismatch(mismatch) => TaskStatusReply::Mismatch(mismatch),
    }
}

/// long poll 挂在 `entry.changed` 上等到调用方下发的预算用完才回 `Pending`，drop 时只释放名额与 `Notified`。
/// 并发受 `polls` 限制，抢不到名额立即回 `Pending`，调用方按 `control_timeout` 补足间隔后重试。
async fn result_reply(
    target: Target,
    wait: Duration,
    polls: &Arc<Semaphore>,
    metrics: &TaskMetrics,
) -> TaskResultReply {
    let entry = match target {
        Target::Entry(entry) => entry,
        Target::NotFound => return TaskResultReply::NotFound,
        Target::Mismatch(mismatch) => return TaskResultReply::Mismatch(mismatch),
    };
    let mut permit = None;
    let settled = async {
        loop {
            let changed = entry.changed.notified();
            match entry.result_snapshot() {
                ResultSnapshot::Pending => {
                    if permit.is_none() {
                        match polls.clone().try_acquire_owned() {
                            Ok(acquired) => permit = Some(acquired),
                            Err(_) => {
                                metrics.record_control_reject(ControlRejection::ResultPolls);
                                return TaskResultReply::Pending;
                            }
                        }
                    }
                    changed.await
                }
                ResultSnapshot::Expired => return TaskResultReply::Expired,
                ResultSnapshot::Stored { wire, .. } => return TaskResultReply::Stored(wire),
            }
        }
    };
    match tokio::time::timeout(wait, settled).await {
        Ok(reply) => reply,
        Err(_) => TaskResultReply::Pending,
    }
}

async fn await_terminal(entry: &Arc<Entry>) -> TaskCancelReply {
    loop {
        let changed = entry.changed.notified();
        let status = entry.status();
        if status.is_terminal() {
            return if status == TaskStatus::Cancelled {
                TaskCancelReply::Cancelled
            } else {
                TaskCancelReply::TooLate(status)
            };
        }
        changed.await;
    }
}

fn encode<T: Serialize>(reply: &T) -> Result<Bytes, TaskSubmitError> {
    crate::codec::encode_bounded(reply, MAX_REMOTE_ENCODED_BYTES)
        .map_err(|_| TaskSubmitError::Serialization)
}

#[cfg(test)]
mod tests {
    use super::{
        owner_wait, Arc, Bytes, Duration, TaskControlOperation, TaskService, TaskSubmitError,
        MIN_OWNER_WAIT, OWNER_WAIT_RATIO,
    };
    use crate::{InstalledTaskAdapter, LocalCronPlacement, TaskSettings};

    #[test]
    fn the_owner_budget_always_leaves_room_for_one_round_trip() {
        let deadline = Duration::from_secs(1);
        assert_eq!(owner_wait(deadline), Duration::from_millis(750));
        // 下限只在仍短于调用方期限时抬高预算。
        assert_eq!(owner_wait(Duration::from_millis(60)), MIN_OWNER_WAIT);
        // 调用方期限本身容不下下限时退回比例值，`Pending` 仍早于期限到达。
        let tight = Duration::from_millis(10);
        assert!(owner_wait(tight) < tight);
        assert_eq!(owner_wait(tight), tight.mul_f32(OWNER_WAIT_RATIO));
    }

    #[tokio::test]
    async fn malformed_control_bytes_are_rejected_without_touching_any_record() {
        let service = TaskService::with_adapter_and_placement(
            TaskSettings::default(),
            InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
        )
        .unwrap();
        let result = service
            .accept_task_control(
                TaskControlOperation::Status,
                Bytes::from_static(b"\xff\xffnope"),
            )
            .await;
        assert_eq!(result.unwrap_err(), TaskSubmitError::Serialization);
        service.shutdown().await.unwrap();
    }
}
