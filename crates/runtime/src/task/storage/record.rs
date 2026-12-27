use super::{Exclusive, MAX_STORED_TASK_BYTES, TaskStoreError, UniqueKey};
use crate::task::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;

/// 存储层记录的任务类型标识（键、声明名与协议版本号）。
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

/// 提交至持久化存储的任务接纳记录。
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
    pub priority: crate::task::TaskPriority,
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

/// `admit_all` 结论未知时用于探测整批是否落库的候选任务 ID：优先取首条不含唯一键与幂等键的记录（整批落库时它必然存在）；全批均带键时回退取首条候选 ID，但若该项复用存量记录则此 ID 不会落库，查不到不等于未执行，须按业务结果核对。
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
pub(crate) fn batch_witness(tasks: &[TaskAdmission]) -> Option<TaskId> {
    let fresh = tasks
        .iter()
        .find(|task| task.unique.is_none() && task.idempotency.is_none());
    fresh.or(tasks.first()).map(|task| task.id)
}

/// 任务执行租约围栏令牌，由任务 ID、记录代次、持有者标识与递增领取序号组成。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskLease {
    pub id: TaskId,
    pub incarnation: [u8; 16],
    pub owner: [u8; 16],
    pub generation: u64,
}

/// 持久化存储中的完整任务记录。
#[derive(Clone)]
pub struct StoredTask {
    pub admission: TaskAdmission,
    pub status: TaskStatus,
    pub result: Option<Bytes>,
    pub lease: Option<TaskLease>,
}

/// 不含输入载荷的任务状态与终态结果轻量快照。
#[derive(Clone)]
pub struct TaskSnapshot {
    pub task_type: StoredTaskType,
    pub status: TaskStatus,
    pub result: Option<Bytes>,
    pub lease: Option<TaskLease>,
    /// 终态保留的代次用于确认应答丢失的提交；自定义存储无法提供时填 `None`，沿用结果比对。
    pub settled_generation: Option<u64>,
}

#[cfg(all(test, any(feature = "task-sql", feature = "task-redis")))]
mod tests {
    use super::*;
    use crate::task::UniquePolicy;

    fn sample(keyed: bool, unique: bool) -> TaskAdmission {
        TaskAdmission {
            id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
            task_type: StoredTaskType {
                kind: 100,
                name: "test.witness".into(),
                version: 1,
            },
            input: Bytes::new(),
            due_unix_ms: 0,
            scheduled: false,
            idempotency: keyed.then_some([1; 32]),
            fingerprint: [2; 32],
            actor: Actor::system(),
            priority: crate::task::TaskPriority::Normal,
            trace: None,
            exclusive: None,
            unique: unique.then_some(UniqueKey {
                digest: [3; 32],
                policy: UniquePolicy::UntilStarted,
                period: None,
                replace: None,
            }),
        }
    }

    #[test]
    fn batch_witness_prefers_unkeyed_entry_and_falls_back_to_first() {
        assert_eq!(batch_witness(&[]), None);

        let keyed = sample(true, false);
        let unique = sample(false, true);
        let plain = sample(false, false);
        assert_eq!(
            batch_witness(&[keyed.clone(), unique.clone(), plain.clone()]),
            Some(plain.id)
        );
        assert_eq!(batch_witness(&[keyed.clone(), unique]), Some(keyed.id));
    }
}
