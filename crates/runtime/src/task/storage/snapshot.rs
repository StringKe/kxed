use super::{StoredTaskType, TaskSnapshot};
use crate::task::TaskStatus;
use bytes::Bytes;
use std::time::Duration;

/// 按任务 ID 查询状态的三种结果：`Expired` 表示终态记录已过保留期但尚在物理清理宽限期内，`Absent` 表示记录从未存在或已物理回收。
#[derive(Clone)]
pub enum Inspection {
    Found(TaskSnapshot),
    Expired { expired_at_unix_ms: i64 },
    Absent,
}

impl Inspection {
    pub fn found(self) -> Option<TaskSnapshot> {
        match self {
            Self::Found(snapshot) => Some(snapshot),
            Self::Expired { .. } | Self::Absent => None,
        }
    }
}

/// 租约持有期间提交的任务状态与输入检查点。
#[derive(Clone)]
pub struct TaskCheckpoint {
    pub input: Bytes,
    pub due_unix_ms: i64,
    pub status: TaskStatus,
    /// 写入方的执行尝试次数；内置后端在同一租约内拒绝 `attempt` 倒退的滞后写入，读回快照时置 0（以 `input` 内信封为准）。
    pub attempt: u32,
    /// 同租约内按发起顺序单调递增的写序号（幂等重发时不变），用于拒绝同 `attempt` 内乱序滞后写入；读回快照时置 0。
    pub sequence: u64,
}

/// 有效租约的剩余时长与当前检查点快照。
#[derive(Clone)]
pub struct TaskLeaseSnapshot {
    pub remaining: Duration,
    pub task_type: StoredTaskType,
    pub checkpoint: TaskCheckpoint,
}
