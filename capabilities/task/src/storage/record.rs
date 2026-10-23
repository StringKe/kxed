use super::{Exclusive, TaskStoreError, UniqueKey, MAX_STORED_TASK_BYTES};
use crate::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredTaskType {
    pub kind: u64,
    pub name: String,
    pub version: u32,
}

impl StoredTaskType {
    pub(crate) fn is_valid(&self) -> bool {
        self.kind > 31 && self.version > 0 && valid_name(&self.name)
    }
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.is_ascii()
        && !name
            .bytes()
            .any(|byte| byte == 0 || byte.is_ascii_whitespace())
}

#[derive(Clone)]
pub struct TaskAdmission {
    pub id: TaskId,
    pub task_type: StoredTaskType,
    pub input: Bytes,
    /// `scheduled` 为 false 时存储写入它与存储时钟的较小者：接纳方按本机时钟唤醒领取，领取按存储时钟判断到期。
    pub due_unix_ms: i64,
    pub scheduled: bool,
    pub idempotency: Option<[u8; 32]>,
    pub fingerprint: [u8; 32],
    pub actor: Actor,
    /// 领取顺序：同一批声明里高优先级先于低优先级，同级按 `due_unix_ms` 与 id。
    pub priority: crate::TaskPriority,
    /// 提交时的 trace 上下文；执行端以它为 `task.run` 的父节点，提交与执行在同一条 trace 里。
    pub trace: Option<kxed_core::TraceContext>,
    /// 互斥键：同键的记录同一时刻至多一条持有租约在执行，见 `ClaimedTasks::skipped`。
    pub exclusive: Option<Exclusive>,
    /// 唯一键：同键记录仍在挡住新提交的阶段时，接纳返回那一条的 id 而不写入；只在接纳时生效，读回的记录不带它。
    pub unique: Option<UniqueKey>,
}

impl TaskAdmission {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !self.task_type.is_valid() || self.input.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// `admit_all` 结论未知时带回的 id：第一条不带唯一键与幂等键的记录只可能是新写入的，读它即知整批是否写入；
/// 整批都带键时只能取第一条，它可能命中已有记录，这时按同样的键重提收敛。
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
pub(crate) fn batch_witness(tasks: &[TaskAdmission]) -> Option<TaskId> {
    let fresh = tasks
        .iter()
        .find(|task| task.unique.is_none() && task.idempotency.is_none());
    fresh.or(tasks.first()).map(|task| task.id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskLease {
    pub id: TaskId,
    pub incarnation: [u8; 16],
    pub owner: [u8; 16],
    pub generation: u64,
}

#[derive(Clone)]
pub struct StoredTask {
    pub admission: TaskAdmission,
    pub status: TaskStatus,
    pub result: Option<Bytes>,
    pub lease: Option<TaskLease>,
}

#[derive(Clone)]
pub struct TaskSnapshot {
    pub task_type: StoredTaskType,
    pub status: TaskStatus,
    pub result: Option<Bytes>,
    pub lease: Option<TaskLease>,
}
