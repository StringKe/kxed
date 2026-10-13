use super::{StoredTaskType, TaskSnapshot};
use crate::TaskStatus;
use bytes::Bytes;
use std::time::Duration;

/// 按 id 读取的三种结论。`Expired` 是终态记录已过保留期、尚未物理删除：读方据此回 410，
/// 只有从未存在或已被回收的记录才是 `Absent`。
#[derive(Clone)]
pub enum Inspection {
    Found(TaskSnapshot),
    Expired { expired_at_unix_millis: i64 },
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

#[derive(Clone)]
pub struct TaskCheckpoint {
    pub input: Bytes,
    pub due_unix_millis: i64,
    pub status: TaskStatus,
    /// 写入方的 attempt。迟到的旧写入可能在更新的检查点之后才到达存储，内置后端在同一租约内拒绝 attempt 倒退的写入；
    /// 读回的快照不还原它，为 0，attempt 以 `input` 为准。
    pub attempt: u32,
    /// 同一租约内按发起顺序递增的写序号，重发同一检查点时不变。同一 attempt 的 begin 与 interrupt 无法靠 attempt 区分先后，
    /// 内置后端在同一租约内拒绝序号倒退的写入；读回的快照为 0。
    pub sequence: u64,
}

#[derive(Clone)]
pub struct TaskLeaseSnapshot {
    pub remaining: Duration,
    pub task_type: StoredTaskType,
    pub checkpoint: TaskCheckpoint,
}
