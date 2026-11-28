use super::GraphRoot;
use crate::task::capacity::{ByteLease, CapacityLease};
use crate::task::registry::{ErasedReducer, ErasedRunner};
use crate::task::{ChildKey, MapReport, TaskId, TaskStatus};
use bytes::Bytes;
use std::sync::Arc;
use tokio::sync::OwnedSemaphorePermit;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ChildId {
    pub root: TaskId,
    pub ordinal: u32,
}

impl ChildId {
    /// 独立派生域避免子任务 ID 与 root ID 的结构性碰撞。
    pub fn context_id(self) -> TaskId {
        let mut input = [0_u8; 20];
        input[..16].copy_from_slice(self.root.as_bytes());
        input[16..].copy_from_slice(&self.ordinal.to_be_bytes());
        let digest = blake3::derive_key("kxed.task.map.child.task-id.v1", &input);
        let mut bytes = [0_u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        TaskId::from_bytes(bytes)
    }
}

/// child 失败的成因二分：业务自己拒绝，还是执行/传输侧故障。
/// `MapReport` 只有固定计数，没有它就无法把远端超时与 `Err(E)` 分开诊断。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChildFailureClass {
    Business,
    Transport,
}

/// child 终态计数的唯一写入点：`failed` 与两个成因子计数必须一起递增，否则 `failed_business + failed_transport == failed` 这条不变量会漂移。
/// 返回 false 表示这个状态不是图 child 的合法终态（非终态，或图 child 不允许的 `Dead`），什么都没计。
#[must_use]
pub(crate) fn tally(
    report: &mut MapReport,
    status: TaskStatus,
    failure: ChildFailureClass,
) -> bool {
    match status {
        TaskStatus::Succeeded => report.succeeded += 1,
        TaskStatus::Failed => {
            report.failed += 1;
            match failure {
                ChildFailureClass::Business => report.failed_business += 1,
                ChildFailureClass::Transport => report.failed_transport += 1,
            }
        }
        TaskStatus::Cancelled => report.cancelled += 1,
        TaskStatus::DeadlineExceeded => report.deadline_exceeded += 1,
        TaskStatus::Lost => report.lost += 1,
        _ => return false,
    }
    true
}

pub(crate) enum MapperExecution {
    Mapped,
    Reducer(Box<dyn ErasedReducer>),
    MapError(Bytes),
    ResultTooLarge,
    Codec,
}

pub(crate) struct MapperJob {
    pub root: Arc<GraphRoot>,
    pub runner: Arc<dyn ErasedRunner>,
    pub payload: Bytes,
}

pub(crate) struct ReducerJob {
    pub root: Arc<GraphRoot>,
    pub reducer: Box<dyn ErasedReducer>,
}

pub(crate) struct ChildWork {
    pub id: ChildId,
    pub key: ChildKey,
    pub kind: u64,
    pub version: u32,
    pub runner: Arc<dyn ErasedRunner>,
    pub payload: Bytes,
    pub attempt: u32,
    pub result_limit: usize,
    pub _payload_lease: CapacityLease,
    pub result_lease: CapacityLease,
    pub graph_lease: ByteLease,
    pub root_lease: CapacityLease,
    pub in_flight: Option<OwnedSemaphorePermit>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 存储读回的记录不受注册校验约束：`Dead` 与非终态都只回 false，不 panic，也不改计数。
    #[test]
    fn a_status_no_graph_child_may_end_in_is_refused_without_counting() {
        for status in [
            TaskStatus::Dead,
            TaskStatus::Queued,
            TaskStatus::Running,
            TaskStatus::WaitingChildren,
        ] {
            let mut report = MapReport::default();
            assert!(!tally(&mut report, status, ChildFailureClass::Transport));
            assert_eq!(report, MapReport::default(), "{status}");
        }
        let mut report = MapReport::default();
        assert!(tally(
            &mut report,
            TaskStatus::Failed,
            ChildFailureClass::Business
        ));
        assert_eq!((report.failed, report.failed_business), (1, 1));
    }
}
